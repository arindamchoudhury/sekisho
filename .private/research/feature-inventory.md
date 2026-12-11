# Feature inventory: Obot, ACH, APM, the identity broker and Cupcake

Sekisho aims to match Obot as a platform, include everything ACH does, and
borrow from APM, the Agentic Identity Broker and Cupcake. This page lists every
feature found in those five projects, grouped by area, with where each comes
from and where they overlap. It is research input, not a decision about what
Sekisho builds.

**Sources** (read 2026-11-08):

| Code | Project | Version | Read |
|---|---|---|---|
| **O** | [Obot](https://github.com/obot-platform/obot) | v0.28.0 | README, ~30 docs pages, budget and token types in code |
| **A** | [ACH](https://github.com/ackstorm/ach) | v1.1.9 | Full repo: resource types, CLI, docs, agent notes; ran nothing (local cluster not started) |
| **P** | [Microsoft APM](https://github.com/microsoft/apm) | v0.35.0 | README, manifest and policy specs, primitives, security, drift and governance docs |
| **B** | [Agentic Identity Broker](https://github.com/zalando-incubator/agentic-identity-broker) | v0.1.143 | README and the 1,850-line architecture document |
| **C** | [Cupcake](https://github.com/eqtylab/cupcake) | v0.5.1 | README and enterprise, signals and built-in policy docs |

"Not found" means the feature was not in the material read, not that it can't
exist.

## 1. Platform and operations

| Feature | From | Notes |
|---|---|---|
| Single container to try (`docker run`) | O | O mounts the Docker socket to run hosted MCP servers; evaluation only |
| Kubernetes and Helm for production | O, A | A requires Kubernetes; O also documents GKE, EKS and AKS reference setups |
| PostgreSQL as the system of record | O, A, B | O has an embedded PostgreSQL option; A projects its Kubernetes resources into PostgreSQL |
| High availability, backup, upgrade and monitoring guides | O | |
| Application-level encryption of stored secrets (AWS KMS, Azure Key Vault, Google Cloud KMS, custom) | O | Off by default in O |
| Envelope encryption of user tokens | B | AWS Encryption SDK with a DynamoDB key store; AWS-specific |
| Separate listeners for end users and admins | B | Limits blast radius of admin endpoints |
| One binary, several service modes | A | `ach operator`, `platform-api`, `forwarder`, `content-service`, `gateway`, `migrate` |
| Edge gateway giving one origin for every service | A | Optional in A |
| Server version header, CLI warns on mismatch | A | |
| Open source with no licence key | A (core), P, B, C | O is MIT but a licence key gates more than 100 users or devices and support; A keeps some features in a paid `ee/` folder |

## 2. Identity and sign-in

| Feature | From | Notes |
|---|---|---|
| OIDC sign-in through an external identity provider | O, A, B | A puts Dex in front; O supports Entra, Okta, OneLogin, JumpCloud, Keycloak, Auth0 (registration needed), plus Local, GitHub, Google |
| SCIM provisioning and deprovisioning | O | Okta, Entra, OneLogin |
| Identity-provider groups mapped to teams at login | A, O | A: default, per-user and per-group team lists; O: groups used directly in policies |
| Browser login and device-code login for headless machines | A, O | A runs its own OAuth 2.1 server with PKCE and RFC 8628 device grant |
| Refresh tokens re-checked against the identity provider | A | A ends all sessions when the provider refuses a refresh |
| Web console session with CSRF protection | A | O also has a web console; its CSRF handling wasn't checked |
| Roles: user, power user, admin, owner | O | A has user and admin |
| Offboarding: revoke every key a person owns | A | `ach-cli admin keys revoke --owner` |
| Trust a second external identity provider for a chat front end | A | e.g. LibreChat's Dex tokens map to an existing user |
| OAuth client metadata documents (CIMD) and dynamic client registration | B, A | A: DCR with rate limits and redirect allow-list |

## 3. Credentials for people, automation and pods

| Feature | From | Notes |
|---|---|---|
| Personal key per user, minted at login | A | `pk_` |
| Environment-scoped keys with expiry, suspend, resume, revoke | A | `ek_`; five effective states: active, suspended, expired, invalid, revoked |
| Re-checking long-running requests every 60 s after a key is suspended or revoked | A | Ends streams mid-flight |
| Per-user cap on the number of keys | A | |
| Scoped API keys for automation ("agent identities") | O | Scoped to chosen MCP servers and capabilities (LLM, skills, device scan), optional expiry, bounded by the owner's permissions |
| Pod ServiceAccount token traded for a short-lived key, no stored secret | A | `KeyGrant` names identity + Environment + ServiceAccount; verified with TokenReview |
| Broker-issued client credentials per registered agent | B | Argon2id-hashed secrets, rotation, revocation |
| Credential helper so tools fetch fresh tokens | A, O | A: `ach-cli token`; O: `obot login --print-token` |
| Keys stored in the OS keyring | O | |

## 4. Model gateway

| Feature | From | Notes |
|---|---|---|
| Provider keys held centrally, never given to users | O, A | A delegates to LiteLLM |
| Any model in OpenAI Chat, OpenAI Responses and Anthropic Messages formats | O | O translates between formats |
| Gemini-native endpoint | A | `/gemini`, with model-name prefix stripping |
| Model list scoped to what the caller may use | O, A | |
| Per-group model access with wildcards and default-model aliases | O | "Profiles" |
| Routing rules with weights, fallbacks and time-to-first-token timeouts | O | |
| Claude subscription pass-through | O | |
| Model capability info (context and output limits) for clients | A | `/v2/model/info`, alias-aware |
| Stripping client attempts to bypass controls (own API key, guardrail overrides, spend tags) | A | Refused with 400 |
| Model aliases resolved centrally | A | Via LiteLLM `model_group_alias` |

## 5. Spend control

| Feature | From | Notes |
|---|---|---|
| USD budgets per person | A, O | |
| Pooled USD budget per environment | A | |
| USD budget per key | A | |
| Budgets per group profile, per person within a profile | O | Metrics: USD spend, tokens, input tokens, output tokens, requests; calendar or rolling windows; admins can be exempt |
| Default budget seeded at first login, admin overrides kept | A | |
| Budget shown to the user (spend, ceiling, reset date, projection) | A | Console and `ach-cli whoami` |
| Usage priced at list rates, cache savings estimated | A (paid edition) | |

## 6. MCP gateway

| Feature | From | Notes |
|---|---|---|
| One governed endpoint per MCP server | A | `/mcp/<name>` |
| Virtual MCP servers combining several servers behind one endpoint | O | Shared (admin) or personal (user) |
| Tool curation: disable, rename, re-describe, prefix tools | O | |
| Layered access: catalog policy → virtual server → profile → user selection → key scope | O | Grants are additive |
| Catalog entries pinned to a snapshot; updates applied deliberately | O | |
| Tool search for very large tool sets | O | Keeps tool definitions out of the model's context |
| Tunnels to MCP servers on private networks (outbound only) | O | |
| Per-user OAuth to MCP servers, with stored user or shared credentials | O | Static pre-registered OAuth clients supported |
| MCP servers sign the user in themselves (OAuth discovery documents served by the gateway) | A | RFC 8414 and RFC 9728 documents, no existence oracle |
| Built-in MCP tester | O | |
| MCP Registry API for catalogs | O | |

## 7. Hosted MCP servers

| Feature | From | Notes |
|---|---|---|
| Run `npx`, `uvx` and container MCP servers as Docker containers or Kubernetes workloads | O | |
| Turn any OpenAPI-described HTTP API into an MCP server | O | One tool per operation |
| Egress rules for hosted servers | O | Through a network-policy provider |
| Scheduling controls for hosted servers | O | |

## 8. Agent-to-agent (A2A)

| Feature | From | Notes |
|---|---|---|
| A2A agents behind the same gateway as models and MCP | A | `/a2a/<name>`; console page. Not found in O |

## 9. Catalogs and registries

| Feature | From | Notes |
|---|---|---|
| Skills registry from Git sources, synced hourly | O | Agent Skills standard |
| Per-skill or per-source access policies | O | |
| MCP catalog from Git (GitOps), stable connection URLs | O | Fork of Obot's public MCP catalog as a starting point |
| Plugin, skill, prompt and artifact resources | A | `Plugin`, `Skill`, `Prompt`, `Artifact` |
| Plugin and skill marketplaces resolved by name (`name@marketplace`) | A, P | |
| Content sources: GitHub, GitLab, Bitbucket, S3, GCS, HTTP, OCI registry | A | O and P: Git hosts |
| Private-repo credentials held centrally | O, A, P | |
| Packages that depend on other packages | P | Full dependency tree with a lock file |
| Registry proxy and air-gapped installs (Artifactory mirror) | P | |

## 10. Environments

| Feature | From | Notes |
|---|---|---|
| One bundle per team: models, MCP servers, A2A agents, guardrails, plugins, skills, prompts, artifacts | A | `Environment`; status conditions show whether it resolved |
| Notice and description per environment | A | |
| Model, MCP and agent groups expanded at reconcile | A | |
| Environments listed and searched by what they contain | A | `ach-cli env list`, `env search` |
| Group profiles granting models, budgets and guardrails | O | Closest O concept; MCP access is a separate profile type |

## 11. Delivery to coding tools

| Feature | From | Notes |
|---|---|---|
| One command loads an environment into a workspace | A | `ach-cli env hydrate`, `env clone`, `launch` |
| Per-item diff on update; uninstall of one item | A | `+ ~ - !` output |
| Coding tools reached | A: Claude Code, Codex, Gemini CLI, OpenCode, Pi. P: Copilot, Claude, Cursor, Codex, Gemini, Antigravity, OpenCode, Windsurf, Kiro, Hermes, Grok (12 targets). O: skills for Claude Code and `~/.agents` | |
| Kinds of content | P: instructions, prompts, agents, skills, hooks, commands, plugins, MCP servers, LSP servers. A: plugins (commands, skills, agents, rules), skills, prompts, artifacts, MCP and model config | P documents a compatibility matrix per target |
| Plugin content namespaced per plugin | A | `/plugin:command` in Claude Code |
| Headless install for CI and init containers | A, P | |
| Local mode without a server | A, P | A: `ach-cli local`; P is local-first |
| OpenCode install manifest and per-user config served by the gateway | A | |
| Bootstrap skill that teaches the agent to use the CLI | O, A | |

## 12. Package integrity and supply chain

| Feature | From | Notes |
|---|---|---|
| Lock file with content hashes and exact commit pins | P | |
| Scanning installed content for hidden Unicode that could hijack an agent | P | Blocks before agents read it |
| SBOM export (CycloneDX, SPDX) | P | |
| Drift detection: rebuild and diff against the working tree | P, A | A: drift check on hydrate |
| Path-traversal, symlink and collision protection on install | P, A | |
| Org policy for allowed sources and transports, child policies can only tighten | P | `apm-policy.yml`, enforced at install and in CI |
| Archive size caps on extraction | A | |

## 13. Identity delegated to backends

| Feature | From | Notes |
|---|---|---|
| Signed identity token minted per backend request | A | `BackendIdentityPolicy`; Ed25519, key rotation without restart |
| Consent broker step before an MCP backend exposes tools | A | |
| User consents once per agent and service; third-party tokens kept in an encrypted vault | B | |
| RFC 8693 token exchange at the gateway | B | Through an Envoy external processor |
| Impersonation rules for trusted bridges (e.g. a Slack bot acting for a user) | B | CEL-authorised |
| Several agents sharing one upstream OAuth client | B | |

## 14. Content guardrails and filters at the gateway

| Feature | From | Notes |
|---|---|---|
| Built-in secrets and PII detection, third-party services (e.g. Presidio) | O | Block, redact or log |
| LLM judge policies on prompts and tool calls | O, C | O: two-pass judge, tokens not charged to users; C: "watchdog" |
| Guardrails applied per profile with CEL conditions and sampling | O | |
| Chained MCP filters: built-in, webhook or MCP filter server | O | Each step recorded in the audit log |
| Team-scoped LiteLLM guardrails | A | Needs a LiteLLM Enterprise licence |
| NeMo and Invariant guardrail libraries | C | |

## 15. On the developer's machine

| Feature | From | Notes |
|---|---|---|
| Device enrolment and inventory of AI clients, MCP servers, skills and plugins | O | Obot Sentry (beta); MDM deployable |
| Tool-call allow-lists enforced through agent hooks | O, C | O: Claude Code, Codex, Cursor, Kiro (experimental); C: Claude Code, Cursor, Factory AI, OpenCode |
| Policies in OPA/Rego compiled to WebAssembly | C | Per-tool policy folders |
| Decisions: allow, modify input, block, warn, require review | C | Modify only in Claude Code and Factory |
| Signals: external programs feeding facts (git branch, CI status) into policy | C | |
| Built-in rules: protected paths, block `--no-verify`, pre-git checks, post-edit checks, context injection | C | |
| Machine-wide policies that projects can't override | C | Global config |
| Policy registry for distributing rule sets | C | Helm-like |
| Local tool calls recorded alongside gateway traffic | O | |

## 16. Human approval of risky actions

| Feature | From | Notes |
|---|---|---|
| Central approval queue for tool calls | B | Approval valid once, per session or permanently; argument patterns decide which future calls it covers |
| "Require review" decision in local policy | C | |

## 17. Audit, usage and observability

| Feature | From | Notes |
|---|---|---|
| MCP request and response audit log | O, A | |
| Model request audit with token use and cost | O, A | |
| Correlated audit across MCP, models, devices and sessions; filters by user, server, tool, model, client, device, key | O | |
| Scheduled audit export | O | |
| Traces and session waterfalls | A (paid edition) | From Langfuse and ClickHouse |
| Conversation classification into work categories | A (paid edition) | |
| Structured decision telemetry for a SIEM | C | |
| Prometheus metrics and alert rules | A | |
| Audit content restricted by role | O | |

## 18. Policy as code

| Feature | From | Notes |
|---|---|---|
| Every object is a Kubernetes resource, applied through GitOps | A | UI drafts can be exported and taken over by Git |
| MCP and skill catalogs and virtual servers from Git | O | Budgets and access policies live in the UI and database |
| Package manifests and org policy in Git, enforced in CI | P | |
| Policies as Rego files in the repo | C | |

## 19. Interfaces

| Feature | From | Notes |
|---|---|---|
| Admin console | O, A, B | B: delegations, sessions and approvals pages |
| End-user console (my keys, budget, environments) | A, O | |
| CLI for users and admins | A, O, P, C | |
| Branding | O | |

## What this changes from the earlier guess

The earlier list of "ACH features Obot lacks" mostly holds:

| Earlier guess | After research |
|---|---|
| Environments as one bundle | **Holds.** Obot splits this across model profiles, MCP profiles and skill policies |
| Plugins and commands for many tools | **Holds.** Obot's CLI installs skills only. APM is stronger than ACH here (12 targets, 9 content kinds) |
| Policy as code | **Partly.** Obot does catalogs and virtual servers from Git, but not budgets or access |
| Environment keys with a full lifecycle | **Partly.** Obot has scoped, expiring keys bounded by the owner, but no suspend or resume, and no budget per key |
| Pod key exchange | **Holds.** Not found in Obot |
| Identity forwarded to MCP backends | **Different approach.** Obot signs users into MCP servers with OAuth and stores their tokens, like the broker. It does not mint ACH-style identity tokens |
| A2A agents | **Holds.** Not found in Obot |

Obot has a lot ACH lacks: virtual MCP servers, hosted MCP servers, tunnels, tool
search, guardrails and filters, routing and fallbacks, SCIM, device inventory
and enforcement, and correlated audit.
