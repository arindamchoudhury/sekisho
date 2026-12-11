# What the market expects from an AI governance platform and capabilities hub

What an AI governance platform with an agent capabilities hub should offer, as
of **2026-11-09**. The [feature inventory](feature-inventory.md) compared five
projects feature by feature. This note looks wider:

- the big vendors' agent control planes;
- the coding tools' own admin controls;
- commercial AI and MCP gateways;
- skill, plugin and MCP registries;
- the standards and rules that buyers check against.

It ends with what Sekisho's
[release 1 design](../superpowers/specs/2026-11-08-sekisho-release-1-design.md)
lacks.

This is research input, not a decision. Nothing here changes the design until
the owner decides. Most facts come from vendor docs, changelogs and release
notes. Where only a third-party write-up says something, the note says so.

## Short answer

- **Every big vendor shipped an agent control plane in 2026.** Microsoft
  Agent 365 (GA 1 May), AWS AgentCore Policy (GA 3 March) and Agent Registry
  (GA August), Google's Agent Registry and Agent Gateway (announced 22 April),
  and GitHub's agent control plane (GA 26 February). They share one shape:
  - a **registry** of every agent, tool and skill;
  - an **identity** for each agent, with a human owner;
  - a **gateway** that checks policy on every call;
  - **evidence** for audit.
- **Every major coding tool now has a settings layer that admins enforce.**
  Claude Code's managed settings, Codex's `requirements.toml`, Copilot's
  `managed-settings.json` and Cursor's MCP allow-list can lock which MCP
  servers, plugin marketplaces, hooks and network domains are allowed. Sekisho's
  delivery writes ordinary config that the developer can edit. Generating the
  enforced layer as well is the biggest gap this research found.
- **The cloud vendors govern their own platforms; the coding-tool vendors
  govern only their own tool.** No vendor-neutral, self-hosted product covers
  several coding tools at once. (Checked again on 2026-11-16 with AWS's
  LiteLLM guidance, Google's Apigee and Anthropic's Claude apps gateway; see
  sections 1 and 3. The Claude apps gateway is the closest product, but it
  serves only Claude Code and Claude Desktop.) Gartner's first Market Guide for Guardian
  Agents (February 2026) says organisations need oversight that is independent
  of any one cloud or identity system. That is the gap Sekisho can fill.
- **Two protocol changes affect release 1.** MCP's 2026-07-28 specification
  made the protocol stateless and tightened authorization. Separately,
  Enterprise-Managed Authorization (ID-JAG), now a stable MCP extension, lets
  the company's identity provider grant MCP access with no consent screen per
  user.
- **The capability hub is now a supply-chain risk.** In a Snyk study of 3,984
  public skills, 76 contained malicious code and 13.4% had at least one
  critical issue. Registries check who published an entry, not whether it is
  safe. Buyers expect a hub to scan entries, review them before approval, pin
  versions and have a kill switch.

## 1. Big-vendor agent control planes

| Vendor | What it offers | Status |
|---|---|---|
| **Microsoft Agent 365** | Registry as the system of record for every agent: install, publish, block, delete, assign owners, **quarantine** one agent without stopping its workflow. Daily or weekly sync of agents from other platforms (AWS, Google, third parties). Each agent gets an **Entra Agent ID** with a human **sponsor**; sponsorship passes to the sponsor's manager when they leave. Takes in risk signals from Zenity, Cyera and Darktrace, matched to the agent's identity. Multi-tenant management | GA 1 May 2026; registry sync GA July 2026. Shadow agents are discovered but not yet blocked; blocking unregistered agents is on the roadmap |
| **AWS Bedrock AgentCore** | **Policy**: rules in natural language compiled to Cedar, enforced at the Gateway, and able to consider **what the agent already did in the session**. **Gateway**: turns REST APIs and Lambda into MCP tools, with interceptors that can exchange tokens. **Identity**: token vault, private-key JWT signed in KMS. **Agent Registry**: agents, tools and skills, metadata only, entries start as drafts until approved, new versions staged beside current ones | Policy GA 3 March 2026; Registry preview April, GA August 2026 |
| **Google Gemini Enterprise Agent Platform** | Agent Identity, Agent Registry (agents, tools, skills; a library of approved tools) and Agent Gateway (one control point for agent-to-tool and agent-to-agent traffic). "Semantic governance policies" check tool calls, including from non-Gemini models | Announced 22 April 2026; Registry GA by October 2026 |
| **AWS model gateways** (added 2026-11-16) | Two ways to put Bedrock and other providers behind one endpoint. **Guidance for Multi-Provider Generative AI Gateway**: LiteLLM on ECS or EKS from Terraform, with virtual keys, per-key and per-team budgets, model access lists, Bedrock Guardrails and logs to S3. For Claude Code and Claude Desktop fleets, AWS's FinOps playbook of 30 October 2026 recommends Anthropic's **Claude apps gateway** (section 3) instead, and LiteLLM for mixed providers | Solutions Library guidance, not a managed service. Model calls only: no MCP servers, skills or plugins. AWS says to treat gateway spend as a guardrail and reconcile it with the Cost and Usage Report |
| **Google Apigee as an AI gateway** (added 2026-11-16) | Policies added to ordinary Apigee API proxies: `LLMTokenQuota` (per API product and, since 2026, per LLM operation) and `PromptTokenLimit`; Model Armor screening of prompts and answers (`SanitizeUserPrompt`, `SanitizeModelResponse`); semantic cache; model routing; MCP proxies through OAuth and JSON-RPC policies; token and MCP tool dashboards in API hub | GA. Quotas count tokens, not money, and need the exact JSON path of the token count in each answer. The token, cache and Model Armor policies need an Intermediate or Comprehensive environment, listed at $1,460 and $3,431 a month per region (secondary source). Google's own Agent Gateway was still in private preview |
| **GitHub agent control plane** | AI Controls tab for all AI policies. Enterprise MCP allow-list through an **MCP registry URL**: "Registry only" refuses any server not in it. `allowedMcpServers` and `deniedMcpServers` in `copilot/managed-settings.json` in the organisation's `.github-private` repository. View of the last 24 hours of cloud-agent sessions | Control plane GA 26 February 2026; registry allow-list still in preview; managed-settings keys added 6 August 2026. Copilot's cloud agent ignores both allow-lists |
| **Okta for AI Agents** | Agents as identities with lifecycle and posture management; Agent SSO through Cross App Access (ID-JAG) | GA 30 April 2026; Agent SSO GA 24 August 2026 (both dates from secondary sources) |

What they have in common, which a buyer will expect from Sekisho too:

1. An inventory that includes agents nobody registered.
2. An accountable human owner for every agent and credential.
3. Policy kept outside the agent's code, enforced on each call.
4. Approval before a new tool or agent is published.
5. Quarantine of one item without taking down everything.
6. Signals from other security tools feeding into decisions.

## 2. Coding tools' own admin controls

Each coding tool now has two layers of settings: defaults that users can
change, and requirements that an admin enforces. The enforced layer is the
only place that can control **local (stdio) MCP servers, plugins and hooks**,
which never pass through a gateway.

| Tool | Enforced layer | What it can lock | Delivered by |
|---|---|---|---|
| **Claude Code** | Managed settings | Plugin marketplaces (`strictKnownMarketplaces`, `blockedMarketplaces`); force-enabled plugins (`extraKnownMarketplaces` + `enabledPlugins`); only plugin-delivered skills, agents, hooks and MCP servers (`strictPluginOnlyCustomization`); managed MCP servers, hooks and permission rules only (`allowManagedMcpServersOnly`, `allowManagedHooksOnly`, `allowManagedPermissionRulesOnly`); sandbox network domains (`sandbox.network.allowManagedDomainsOnly`, `deniedDomains`) | `managed-settings.json` through device management (MDM), Anthropic's admin console for Team and Enterprise plans, or a Claude apps gateway, whose per-group policy outranks MDM (section 3; added 2026-11-16) |
| **Codex** | `requirements.toml` (a deny from any layer wins) | MCP servers by command or URL (an empty list disables all); sandbox modes, approval policies and web search; command rules; hooks; feature flags | ChatGPT admin (cloud), macOS MDM, or `/etc/codex/requirements.toml` and `%ProgramData%\OpenAI\Codex\requirements.toml` |
| **GitHub Copilot** | Enterprise policy | MCP servers through a registry URL or managed allow and deny lists | `.github-private` repository, enterprise settings |
| **Cursor** | Team MCP allow-list; enterprise hooks | MCP servers by command or URL pattern, plus which of their tools may run automatically. Hooks on shell commands, MCP calls, file reads and edits, and prompts | Dashboard; `hooks.json` at a fixed system path through MDM. Hooks **fail open** unless `failClosed: true` |

The same vendors also report usage:

- **Claude Code:** an analytics API and OpenTelemetry metrics (sessions, lines
  added, commits, PRs, tool acceptance rate, cost, tokens).
- **Cursor:** OpenTelemetry export, an AI code tracking API, and audit logs of
  admin events. The audit-log API returns at most 30 days per query.
- **Copilot:** a usage and return-on-investment view.

On sandboxes, Claude Code's sandbox starts with no network domains allowed and
routes traffic through a proxy. Codex runs with the network off by default.
Docker Sandboxes moved to one microVM per agent in January 2026.

## 3. AI and MCP gateways

| Product | Notable features | Notes |
|---|---|---|
| **agentgateway v1.7.0** (27 Oct 2026, Sekisho's data plane) | Prompt guards now check tool outputs by default; cost analytics by model and user; MCP guardrails through CEL (alpha); built-in model price catalog (v1.6.0); guardrail failure modes | The release notes read don't mention the MCP 2026-07-28 specification or ID-JAG |
| **Obot v0.28.0** (7 Nov 2026) and **v0.27.0** (20 Oct) | LLM gateway profiles with budgets on spend, tokens or requests; virtual MCP servers published through the **MCP Registry API**; trusted caller-identity headers sent to MCP servers; devices tab; Keycloak and OneLogin; SCIM for Entra, OneLogin and Okta; tool search inside virtual MCP servers; egress rules with every request audited; OpenAPI-backed MCP servers; experimental Claude Environments | The target users' current product. v0.28.0 itself warns LLM-gateway users to wait for v0.28.1 |
| **Claude apps gateway** (Anthropic; announced July 2026, deployed on AWS with AWS) | Self-hosted, built into the `claude` binary (`claude gateway --config gateway.yaml`, Claude Code v2.1.195 or later on the server and every laptop) on PostgreSQL 11 or later. Corporate sign-in through any OIDC provider (Dex included) with a device flow, then short-lived bearer tokens, one hour by default. IdP groups map to model allow-lists enforced at `/v1/messages` (`availableModels`, `deniedModels`), to an upstream, and to a **managed-settings policy the gateway serves to Claude Code**: permissions, hooks, environment, `managedMcpServers` (remote servers only), and Claude Desktop's plugin and marketplace settings. These outrank MDM-delivered settings. Spend limits per user, group and organisation (`/v1/organizations/spend_limits`, mirroring Anthropic's Admin API; 429 when reached; optional contracted prices). OTLP telemetry with user and groups, an admin audit log, upstreams Bedrock, Claude Platform on AWS, Google Cloud, Foundry or the Anthropic API with failover. A per-IP limit on device-code guesses (10 per 600 s) | **Claude Code and Claude Desktop only.** Not open source; Anthropic publishes the protocol Claude Code expects from a gateway (its gateway compatibility guide, and `GET /protocol` on a running gateway) so others can implement it. SAML and LDAP aren't supported. Linux servers only. Claude Code's `/login` connects only to a gateway whose name resolves to private addresses. Gateway sessions don't fetch the claude.ai admin console's server-managed settings. The nearest product to Sekisho for teams that use only Claude. Added 2026-11-16 |
| **Solo Enterprise for agentgateway**, standalone mode (10 Sept 2026) | The closed edition of Sekisho's data plane, now outside Kubernetes too: management UI, database-backed config store, MCP server registration, token budgets and spend attribution, MCP tool fingerprinting against rug pulls, STS token exchange, CIMD | Needs a licence key from Solo.io. Solo.io writes most of agentgateway; design risk 13. Added 2026-11-09 |
| **Agent Router** (formerly Envoy AI Gateway; 1.0 on 23 June 2026, renamed 10 Sept 2026) | One OpenAI-compatible API over 16 providers with format translation; MCP gateway with multiplexing, OAuth and CEL tool authorisation; token counting | Apache-2.0, Go on Envoy, Kubernetes-first. Several companies behind it (Tetrate, Bloomberg, Nutanix). The likeliest second data plane if risk 13 bites. Added 2026-11-09 |
| **Kong AI Gateway 3.14** (April 2026) | Model, MCP and A2A traffic in one runtime; MCP tool access lists; tool filtering by OAuth scope; RFC 8693 token exchange; MCP registry | Apache-2.0 core, but the key AI plugins need an Enterprise licence |
| **Portkey** | Budgets per key and workspace; 20+ built-in guardrails; MCP gateway with per-user tool provisioning; skill-level access control (April 2026) | Bought by Palo Alto Networks in May 2026 |
| **TrueFoundry** | Virtual MCP servers; server catalog with a vetting workflow; guardrails before and after tool calls | Commercial |
| **Runlayer** | Endpoint agent, deployed through MDM, that finds and blocks unmanaged MCP servers, skills and client configs; scans tool descriptions, arguments and outputs for prompt injection and PII | Commercial; details only through a sales demo |
| **Mintive** (formerly MintMCP) | Virtual MCP servers per use case, with membership from SCIM; "agent bundles" with their own identity and credentials that can be rotated separately | Hosted service, aimed at coding assistants |
| **Docker MCP Gateway**, **ToolHive** | One container per server, signed images; ToolHive adds a registry, runtime, policy and portal | Self-hosted. Containers don't replace sign-in, authorization or audit |
| **Lunar MCPX**, **JFrog MCP Registry** | MCPX rewrites tool descriptions before agents see them; JFrog refuses unverified servers when they are requested | Most MCP registries only list servers. A client can still connect to one that isn't listed unless something enforces the list |

The market is consolidating, with security vendors buying gateways. Products
are converging on one runtime for model, MCP and A2A traffic, which
agentgateway already provides.

## 4. Capabilities hubs: registries, skills and plugins

- **Agent Skills became an open standard** (agentskills.io, 18 December 2025),
  with 40+ clients including Codex, Copilot and ChatGPT.
- **The official MCP Registry** (registry.modelcontextprotocol.io) is still in
  preview:
  - its API was frozen on 24 October 2025 and has no v1 GA date;
  - server names are reverse-DNS, verified through GitHub, DNS or an HTTP
    `.well-known` file;
  - it is designed to feed sub-registries, which can add their own checks
    (manifests, signing keys, hashes);
  - it verifies who published a server, not whether the server is safe.
- **Malicious content is common.** Snyk found 76 malicious skills among 3,984,
  mostly from the ClawHub marketplace; every one triggered malicious-code
  detectors, and 91% also used prompt injection. Separately, about 7,600
  malicious GitHub repositories were found, 800+ of them posing as skills or
  MCP servers. Research in 2026 shows static scanners can be evaded, for
  example by skills that are harmless alone but harmful together.
- **Scanning is now offered by:**
  - Claude Enterprise, which scans uploaded skills and plugins;
  - Snyk Agent Scan, for MCP servers and skills;
  - Socket, for skills.sh;
  - ClawHub, using VirusTotal plus code analysis by an LLM.
- **"Rug pulls":** a remote MCP server changes a tool's description or schema
  after it was approved. CVE-2025-54136 did this in Cursor. The OWASP MCP
  security cheat sheet recommends hashing each approved tool's full
  definition, refusing calls when it changes, and asking for re-approval.
  Obot handles this. Pinning catches changed definitions, not changed
  server-side behaviour.
- **Hub features that keep coming up:**
  - entries start as drafts and need approval;
  - new versions are staged beside the current one before promotion;
  - entries can be marked internal or experimental;
  - each entry has an owner;
  - usage and failure rates are shown per entry;
  - users can request an entry, which an admin approves.

## 5. Standards and rules

| Item | What matters for Sekisho |
|---|---|
| **MCP specification 2026-07-28** | Stateless core: no initialize handshake and no `Mcp-Session-Id`; state passes as explicit handles. `server/discover` lets clients find out what a server can do. Multi-round-trip requests replace server-initiated requests (sampling, elicitation, roots). Tasks became an extension. Authorization: authorization servers should return `iss` (RFC 9207) and clients must check it; clients key credentials by issuer. Client registration order: pre-registered client, then CIMD, then dynamic client registration |
| **Enterprise-Managed Authorization** (MCP extension, stable) | The client gets an ID-JAG from the company's identity provider and swaps it at the MCP server's authorization server (RFC 7523 JWT bearer grant). Users get connected servers at first sign-in, with no per-app consent screen. Supported by Okta, Auth0 (early access), WorkOS, Descope, VS Code and Atlassian's Rovo MCP server. ID-JAG itself is still an IETF draft |
| **OWASP Top 10 for Agentic Applications** (9 Dec 2025) | ASI01 goal hijack · ASI02 tool misuse · ASI03 identity and privilege abuse · ASI04 supply chain · ASI05 unexpected code execution · ASI06 memory and context poisoning · ASI07 insecure agent-to-agent communication · ASI08 cascading failures · ASI09 misplaced human trust · ASI10 rogue agents. Mapped to Sekisho in section 7 |
| **NIST** | The CAISI AI Agent Standards Initiative launched 17 February 2026. An NCCoE concept paper on agent identity and authorization (5 February 2026) proposes using OAuth 2.x, OIDC and SPIFFE for agents and warns against generic service accounts. SP 800-53 control overlays for agents are in progress, with no date |
| **EU AI Act** | The Digital Omnibus (Regulation (EU) 2026/1744, in force 27 July 2026) moves stand-alone high-risk duties to 2 December 2027 and product-embedded ones to 2 August 2028. Transparency (Article 50) and general-purpose model duties stayed on schedule. Coding agents are rarely high-risk themselves, but buyers still ask for an inventory and logs. Not legal advice |
| **ISO/IEC 42001** | 38 Annex A controls. The AI system inventory is the first document auditors ask for and the one most often inadequate. Event logging and life-cycle records are also checked. Advice from audit guides: export the inventory on a schedule, dated, rather than generating it at audit time |
| **FinOps (FOCUS)** | FOCUS 1.2 added token and virtual-currency billing; 1.3 added split cost allocation; 1.5, due December 2026, adds model, input/output, cache status and who made the request. FinOps guidance is to show teams their spend before charging it back |
| **Agent Trace** (Cursor, RFC v0.1.0, January 2026) | Draft format recording which lines of code an AI wrote, and with which model. Supported by Cognition, Cline and OpenCode; on Thoughtworks' "assess" list |
| **Human approval** | Patterns in use: CIBA with Rich Authorization Requests (approval on a phone, bound to the exact action), URL-mode elicitation in MCP, and long-running workflow approvals. Advice: approve each action, bound to a hash of the action, for irreversible or spending actions |

## 6. Feature list for Sekisho

The features below come from sections 1 to 5. Each table says where Sekisho
stands:

- **R1**: in the release 1 design;
- **R2** to **R4**: planned for that release;
- **Not planned**: considered and left out.

When this note was written, many rows said **Gap**: not planned anywhere.
The owner placed every gap on 2026-11-09 and 2026-11-10 (section 8), and
the rows now show where each went.

### A. Inventory and catalog (the hub)

| Feature | Who has it | Sekisho |
|---|---|---|
| One catalog of models, MCP servers, A2A agents, skills, plugins and prompts | Everyone | R1 (9.9) |
| Entries pinned to a version, with updates applied on purpose | Obot, AWS | R1 (commit pins) |
| **Owner or sponsor on every entry, environment and key**, handed over when the person leaves | Microsoft, Okta, AWS | R1, on catalog entries and environments as well as keys, handed over at offboarding |
| **Lifecycle states**: draft → approved → deprecated → retired | AWS, TrueFoundry | R2 |
| **Requests**: a user asks for an MCP server or skill and an admin approves it | Snowflake guide, AWS | R2 |
| **Serve the catalog through the MCP Registry API**, per environment | Obot v0.28, GitHub (consumes it), Kong | R2. Copilot and VS Code can then enforce Sekisho's list with no adapter ("Registry only") |
| Read entries from the official MCP Registry or a sub-registry | ToolHive, Kong | R2, with the Registry API endpoint. R1 reads Git sources only |
| Tool search for large tool sets | Obot | Not planned |
| Usage per entry (who uses it, failure rate), and entitlements nobody uses | TrueFoundry, Copilot ROI view | R3, with adoption analytics |
| Inventory export on a schedule, dated, as audit evidence | ISO 42001 guides | R3, with the compliance mapping |

### B. Identity and ownership

| Feature | Who has it | Sekisho |
|---|---|---|
| Sign-in through the company's identity provider, with groups | Everyone | R1 (Dex) |
| SCIM | Obot, Microsoft, Okta | R2 |
| **Accept ID-JAG (Enterprise-Managed Authorization)** so the identity provider grants MCP access with no consent screen | Okta, Auth0, VS Code, Atlassian | R2 |
| Obtain per-user tokens for remote MCP servers through ID-JAG instead of an OAuth flow per user | Atlassian Rovo as a server | R2, after a spike. Would ease 9.7 where the identity provider supports it |
| Own identity for CI and automation, with expiry, suspend and revoke | ACH, Mintive | R1 (environment keys) |
| Exchange a workload's identity token (Kubernetes ServiceAccount, CI OIDC) for a short-lived key | ACH, NCCoE paper | R2, for pods and for CI OIDC tokens (GitHub Actions, GitLab CI) alike |
| Signed caller identity sent to MCP servers | Obot v0.28, ACH | R3 |

### C. Policy at the gateway

| Feature | Who has it | Sekisho |
|---|---|---|
| Model, MCP and A2A traffic in one runtime | Kong, agentgateway | R1 |
| Tool allow-lists per environment | Everyone | R1 |
| **Tool-definition pinning** against rug pulls | Obot, OWASP cheat sheet | R3; needs a spike on agentgateway's MCP hook |
| Rules that depend on earlier actions in the session (for example, no `send_email` after reading secrets) | AWS AgentCore Policy | R3. R4's Rego rules are for the device, not the gateway |
| Guardrails: prompt injection in tool outputs, secrets and PII, LLM judge | agentgateway v1.7, Obot, Portkey | R3 (agentgateway has much of it built in) |
| Model routing and fallbacks | Obot, everyone | R2 |
| Egress rules for hosted MCP servers, with every request audited | Obot v0.27 | R2, with hosted MCP servers: blocked by default, each server listing the hosts it may reach |

### D. Policy enforced on the developer's machine

| Feature | Who has it | Sekisho |
|---|---|---|
| Deliver skills, plugins, MCP and model config to several tools | ACH, APM | R1 |
| **Generate each tool's enforced settings** from the environment: Claude Code managed settings, Codex `requirements.toml`, Copilot managed settings, Cursor allow-list. Allow only the environment's MCP endpoint and its local servers, its plugin marketplace, its hooks and its network domains | The tool vendors (each for its own tool only) | R2, after design work. The one place local MCP servers, plugins and hooks can be enforced. Delivery through MDM, Git mode (a PR to `.github-private`), or pasting into a vendor console |
| Agent settings: default model, approval mode, sandbox mode | Blue, Codex requirements | Default model per environment: R1. Sandbox and approval modes: R2, with enforced settings |
| Report unmanaged MCP servers, marketplaces and skills already in local tool configs | Runlayer, Microsoft Defender, C1 | R1, report only, in `sekisho status`, kept on the machine. Across the company: R4 device agent |
| Block unmanaged agents and servers | Runlayer, Microsoft (roadmap) | R4 |

### E. Supply-chain safety of capabilities

| Feature | Who has it | Sekisho |
|---|---|---|
| Lock file with content hashes, path-traversal and size checks, hidden-Unicode scan | APM | R1 |
| **Pluggable scanners on catalog sync** (Snyk Agent Scan, an LLM review, VirusTotal), blocking on findings | Claude Enterprise, ClawHub, Socket | R2 |
| Verified publisher and namespace, signatures and provenance | MCP Registry, Docker | R2: signature checks on Git sources and hosted servers' images; publisher identity from the MCP Registry |
| Diff and re-approval when an entry changes | AWS staged versions | R2, with the entry lifecycle. R1: the admin applies each synced update, with no review view |

### F. Human approval

| Feature | Who has it | Sekisho |
|---|---|---|
| Approval queue for risky tool calls, valid once, per session or always | Identity broker, Cupcake | R3 |
| Approval on a phone, bound to the exact action (CIBA + RAR) | Auth0, WorkOS | R3, with human approval |
| Approval inside the MCP flow | MCP spec | R3. Design for the 2026-07-28 spec's multi-round-trip requests, not server-initiated elicitation |

### G. Spend and FinOps

| Feature | Who has it | Sekisho |
|---|---|---|
| USD budgets per person, environment and key | ACH, Obot | R1 |
| Budgets on tokens or requests, rolling windows | Obot | Rolling windows: R1. Token and request limits: R2, with importing Obot's budgets |
| **Alerts at thresholds** (for example 50%, 80% and 100%) through webhook or chat | Common in FinOps tools | R1, by signed webhook |
| Spend reports by cost centre for showback | FinOps guidance | R1: environment labels, such as a cost centre, travel as FOCUS tags, and FinOps tools make the report |
| **Spend export in FOCUS format** | FinOps Foundation | R1 (FOCUS 1.5 lands December 2026) |
| Forecast and anomaly flags | FinOps tools | Not planned: FinOps tools do it from the FOCUS export |

### H. Audit, evidence and analytics

| Feature | Who has it | Sekisho |
|---|---|---|
| Model and tool calls, access decisions and admin changes | Everyone | R1 |
| Correlated sessions across models, MCP and devices | Obot | R3 |
| SIEM export (OpenTelemetry, syslog) | Cursor, Cupcake | R3, streamed, with full audit. R1 exports CSV and JSON |
| Tamper-evident audit (hash chain) | Research; asked for by auditors | R3 |
| Adoption analytics: active users, accepted lines, PRs | Claude Code, Cursor, Copilot | R3. Sekisho could collect each tool's OpenTelemetry |
| AI code attribution (Agent Trace) | Cursor, Cognition | Not planned. Too early; worth watching |
| Compliance mapping (OWASP agentic Top 10, ISO 42001, NIST) | Governance vendors | R3; documentation work, mostly |

### I. Response

| Feature | Who has it | Sekisho |
|---|---|---|
| Suspend or revoke a key, ending running streams | ACH | R1 (under 2 s) |
| **Kill switch: quarantine one catalog entry in every environment at once** | Microsoft | R1 (quarantine) |
| **Accept risk signals from other tools** (webhook) to suspend a key, user or entry | Microsoft (Zenity, Cyera, Darktrace) | R2 |

## 7. OWASP agentic Top 10 against Sekisho

| Risk | Sekisho in release 1 | Later or missing |
|---|---|---|
| ASI01 goal hijack | Nothing at the gateway | Guardrails on tool outputs (R3; agentgateway checks tool outputs by default from v1.7) |
| ASI02 tool misuse | Tool allow-lists per environment | Rules that depend on the session's earlier actions (R3) |
| ASI03 identity and privilege abuse | Own OAuth server, short tokens, keys per environment, offboarding, owners on entries and environments | ID-JAG, workload identity exchange (R2) |
| ASI04 supply chain | Commit pins, content hashes, hidden-Unicode scan | Scanners and signature checks (R2), tool-definition pinning (R3) |
| ASI05 unexpected code execution | Nothing | Enforced sandbox settings (R2), device agent (R4) |
| ASI06 memory and context poisoning | Nothing | Out of scope for now |
| ASI07 insecure agent-to-agent communication | A2A behind the same sign-in and access checks | Signed caller identity (R3) |
| ASI08 cascading failures | Budgets, fail-closed hooks | Rate limits on requests and tokens (R2) |
| ASI09 misplaced human trust | Nothing | Human approval (R3) |
| ASI10 rogue agents | Revocation ends streams in 2 s; quarantine of a catalog entry; a local report of unmanaged config | Risk-signal webhook (R2), unmanaged-agent discovery and blocking (R4) |

## 8. What this means for Sekisho

**Outcome (2026-11-09):** the owner placed these gaps in releases 1 to 3. The
placement is in design sections 5, 13 and 14.

**Outcome (2026-11-10):** the owner placed the smaller items from section 6
that the numbered gaps below didn't cover, each beside the item it extends
(design sections 5, 9.2, 9.6, 9.10, 13 and 14):

- **Release 1:** a default model per environment, which `sekisho use`
  writes; labels on environments, such as a cost centre, carried as FOCUS
  tags.
- **Release 2:** rate limits on requests and tokens; CI OIDC tokens beside
  pod token exchange; egress rules for hosted MCP servers; sandbox and
  approval modes; a review diff and signature checks; the official MCP
  Registry as a catalog source.
- **Release 3:** a dated inventory export; usage per catalog entry; audit
  streamed to a SIEM; approval on a phone (CIBA).
- **Not planned:** spend forecasts and anomaly flags, tool search, Agent
  Trace. Checking agentgateway v1.7.0's
source then settled two points below:

- **The new MCP specification:** v1.7.0 negotiates it. New clients'
  `server/discover` is forwarded and merged across servers, and clients fall
  back to the old protocol when any server is old. Its MCP readme (in
  `crates/agentgateway/src/mcp/`) explains this.
- **ID-JAG:** v1.7.0 has an ID-JAG client, `backendAuth.crossAppAccess`, with
  Keycloak, Okta and Auth0 examples. But it needs the user's token from the
  company's identity provider, which Dex doesn't pass through.

### Check now: protocol changes that touch release 1

1. **MCP 2026-07-28 (stateless).** Check whether agentgateway v1.7.0 handles
   clients on the new specification. Its release notes don't say (it does;
   see the outcome above). Release 1 probably needs both old and new clients
   to work:
   - Risk 10 (MCP sessions across gateway replicas) still applies to older
     clients.
   - Sekisho's OAuth server should return `iss` in authorization responses
     (RFC 9207). New clients must check it.
   - The new registration order puts pre-registered clients before CIMD.
     Sekisho could pre-register the release 1 coding tools.
2. **Enterprise-Managed Authorization.** Decide whether Sekisho's OAuth
   server accepts ID-JAGs (RFC 7523 JWT bearer grant). With Dex in front, it
   would have to trust the company's identity provider as an issuer directly.
   Also decide whether Sekisho requests ID-JAGs to get per-user tokens from
   remote MCP servers that support them (9.7). Both could wait for release 2,
   but the token design should leave room for them.

### Gaps, roughly in order of value

Sizes are rough guesses, not estimates.

| # | Gap | Why | Size |
|---|---|---|---|
| 1 | **Enforced settings for each coding tool**, generated from the environment | The only way to enforce local MCP servers, plugins, hooks and network domains. Turns Sekisho's allow-lists from suggestions into rules | Medium per tool. Open question: these settings are machine-wide while environments are per project, so a developer in two environments gets the union |
| 2 | **MCP Registry API endpoint** per environment | Lets Copilot, VS Code and others enforce Sekisho's MCP list with no adapter; Obot has it | Small to medium |
| 3 | **Kill switch for a catalog entry** | Expected response to a malicious skill or compromised server | Small |
| 4 | **Owners on entries, environments and keys**, handed over when people leave | Every vendor control plane has it; auditors ask for it | Small |
| 5 | **Tool-definition pinning** for remote MCP servers | Rug pulls are a known, exploited attack; Obot handles them | Medium; needs a spike on agentgateway's MCP hook |
| 6 | **Scanners on catalog sync**, blocking on findings | 13.4% of public skills have critical issues | Medium (a pluggable interface plus one scanner) |
| 7 | **Budget alerts by webhook**, and **FOCUS spend export** | FinOps teams expect both; cheap with spend already in PostgreSQL | Small |
| 8 | **Entry lifecycle and requests** (draft, approved, deprecated; ask for access) | What makes a catalog a hub rather than a list | Medium |
| 9 | **Risk-signal webhook** that suspends a key, user or entry | Microsoft built this ecosystem; cheap with suspend already built | Small |
| 10 | **Report unmanaged local config** in `sekisho status` (report only) | Shadow MCP is the most-cited 2026 risk; full discovery waits for R4 | Small |
| 11 | **Dated inventory export** and a compliance mapping page | ISO 42001 evidence; mostly documentation | Small |
| 12 | Session-aware rules at the gateway | AWS has it; strong against tool misuse | Large |
| 13 | Adoption analytics from the tools' OpenTelemetry | Buyers ask "is it worth it"; vendors each show only their own tool | Medium |

**Added 2026-11-16: the Claude apps gateway.** This is research input, not
a decision. Anthropic's gateway (section 3) is the closest product to
Sekisho, for Claude only. It bears on Sekisho in three ways:

- **Gap 1, for Claude Code.** Claude Code signs in to the gateway with
  `/login`, then fetches its managed settings from the gateway, and those
  outrank MDM. Anthropic publishes that protocol for other gateways to
  implement. If Sekisho served it, Claude Code would get Sekisho's
  environment as enforced settings with no MDM, and per person rather than
  per machine. That would also answer gap 1's open question for this tool.
  To check before choosing:
  - whether `/login`'s private-address rule fits how Sekisho is deployed;
  - how the protocol's sign-in maps onto Sekisho's OAuth server and device
    flow (plan 2);
  - how often the protocol changes. Anthropic announces breaking changes in
    advance but doesn't promise backward compatibility.
- **What buyers will compare.** For Claude Code it offers OIDC sign-in,
  model allow-lists per group, per-person USD caps, MCP servers and hooks
  pushed as settings, and OTLP with the user's identity. Sekisho's case is
  every coding tool at once, the MCP, skill and plugin catalog, A2A agents,
  and models beyond Claude.
- **Device-code guessing.** It limits guesses per IP (10 per 600 s by
  default). Sekisho deferred this to plan 8. It is one more data point
  beside ACH (no limit) and Obot (only a general per-IP limit).

### Where Sekisho is already well placed

- **Vendor-neutral and self-hosted across coding tools.** Every competitor in
  sections 1 and 2 governs only its own cloud or its own tool, and so does
  Anthropic's Claude apps gateway. Obot is neutral, but needs a licence key
  above 100 users.
- **Model, MCP and A2A traffic in one gateway**, which Kong only reached in
  April 2026 and only with an Enterprise licence.
- **Dollar budgets per key, and streams cut within 2 s of a revocation.** No
  vendor in this research matches that.
- **Policy in Git** fits how platform teams already work, and Git mode could
  also open the PR to GitHub's `.github-private` for Copilot's managed
  settings.

## Sources

All read on 2026-11-09.

**Vendor control planes**
- [What's new in Agent 365 – July 2026](https://techcommunity.microsoft.com/blog/agent-365-blog/whats-new-in-agent-365-%E2%80%93-july-2026/4543654), [May 2026](https://techcommunity.microsoft.com/blog/agent-365-blog/what%E2%80%99s-new-in-agent-365-may-2026/4516340)
- [Govern AI agent identities like employees (Entra)](https://techcommunity.microsoft.com/blog/microsoft-entra-blog/govern-ai-agent-identities-and-access-the-same-way-you-govern-your-employees/4529302)
- [AgentCore Policy GA](https://aws.amazon.com/about-aws/whats-new/2026/03/policy-amazon-bedrock-agentcore-generally-available/), [AgentCore release notes](https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/release-notes.html), [Govern tool access with AgentCore Gateway](https://aws.amazon.com/blogs/machine-learning/govern-ai-agent-tool-access-with-amazon-bedrock-agentcore-gateway/)
- [Introducing Gemini Enterprise Agent Platform](https://cloud.google.com/blog/products/ai-machine-learning/introducing-gemini-enterprise-agent-platform), [release notes](https://docs.cloud.google.com/gemini-enterprise-agent-platform/release-notes)
- [GitHub: Enterprise AI Controls and agent control plane GA](https://github.blog/changelog/2026-02-26-enterprise-ai-controls-agent-control-plane-now-generally-available/), [Copilot CLI registry allow-lists](https://github.blog/changelog/2026-04-16-copilot-cli-supports-custom-registry-based-mcp-allowlists/), [Configure an MCP allow-list](https://docs.github.com/en/enterprise-cloud@latest/copilot/how-tos/administer-copilot/manage-mcp-usage/configure-enterprise-allowlist)
- [Identity providers for AI agents compared](https://tech-insider.org/identity-provider-ai-agents-okta-entra-keycloak-auth0-ping-jumpcloud-2026/) (secondary)
- [Gartner Market Guide for Guardian Agents](https://www.gartner.com/en/documents/7509053) (gated; via [The Hacker News](https://thehackernews.com/2026/03/5-learnings-from-first-ever-gartner.html))

**Coding tools**
- [Claude Code: manage plugins for your organisation](https://code.claude.com/docs/en/plugins/org), [sandboxing](https://code.claude.com/docs/en/sandboxing), [analytics](https://code.claude.com/docs/en/analytics), [Claude Code Analytics API](https://platform.claude.com/docs/en/build-with-claude/claude-code-analytics-api)
- [Codex managed configuration](https://developers.openai.com/codex/enterprise/managed-configuration)
- [Cursor enterprise](https://cursor.com/docs/enterprise), [Cursor MCP](https://cursor.com/docs/mcp), [Cursor audit logs](https://befailproof.ai/ai-coding-agent-admin/cursor-audit-logs/) (secondary)
- [WorkOS: agent sandbox egress defaults](https://workos.com/blog/agent-sandbox-egress-defaults)

**Gateways**
- [agentgateway releases](https://github.com/agentgateway/agentgateway/releases), [Obot releases](https://github.com/obot-platform/obot/releases)
- [11 AI gateways compared (Kosmoy)](https://www.kosmoy.com/resources/blog/best-ai-gateways-2026/), [9 best AI gateways (MarkTechPost)](https://www.marktechpost.com/2026/10/14/best-ai-gateways-2026/), [13 MCP gateways (Obot)](https://obot.ai/blog/the-13-best-mcp-gateways-for-enterprise-teams/) (vendor-written comparisons)

**Cloud model gateways and the Claude apps gateway** (read on 2026-11-16)
- [Claude apps gateway](https://code.claude.com/docs/en/claude-apps-gateway), [its configuration](https://code.claude.com/docs/en/claude-apps-gateway-config)
- [Deploying Anthropic Claude apps gateway for AWS](https://aws.amazon.com/blogs/machine-learning/deploying-anthropic-claude-apps-gateway-for-aws-for-enterprise-workloads/), [InfoQ, 15 July 2026](https://www.infoq.com/news/2026/07/claude-apps-gateway-aws/)
- [Managing Amazon Bedrock costs end to end (AWS, 30 Oct 2026)](https://aws.amazon.com/blogs/machine-learning/managing-amazon-bedrock-costs-end-to-end-a-playbook-for-finops-and-platform-teams/), [Guidance for Multi-Provider Generative AI Gateway on AWS](https://catalog.workshops.aws/genai-gateway-on-aws-guidance/en-US), [Claude Code and Codex on Amazon Bedrock](https://builder.aws.com/content/3FO6lAwSmVPrYMnxczJUtn5h79H/claude-code-and-codex-on-amazon-bedrock-one-control-plane-for-both) (an AWS employee's post)
- [Apigee LLM token policies](https://docs.cloud.google.com/apigee/docs/api-platform/tutorials/using-ai-token-policies), [Model Armor with Apigee](https://docs.cloud.google.com/model-armor/model-armor-apigee-integration), [Apigee release notes](https://docs.cloud.google.com/apigee/docs/release-notes), [Apigee AI gateway alternatives (Maxim)](https://www.getmaxim.ai/articles/apigee-ai-gateway-alternatives/) (secondary; environment prices)

**Hubs and supply chain**
- [Snyk: agent skills threat landscape](https://research.snyk.io/blog/agent-skills-threat-landscape/)
- [The MCP Registry](https://modelcontextprotocol.io/registry/about), [Registry working group charter](https://modelcontextprotocol.io/community/working-groups/registry)
- [Shadow AI inside sanctioned tools (The Hacker News)](https://thehackernews.com/expert-insights/2026/08/shadow-ai-is-now-hiding-inside.html)
- [OWASP secure-agent-playbook #33: rug-pull detection](https://github.com/OWASP/secure-agent-playbook/issues/33), [mcpdef-pin](https://docs.rs/mcpdef-pin/latest/mcpdef_pin/)

**Standards and rules**
- [MCP 2026-07-28 changelog](https://modelcontextprotocol.io/specification/2026-07-28/changelog), [release post](https://blog.modelcontextprotocol.io/posts/2026-07-28/)
- [Enterprise-Managed Authorization](https://modelcontextprotocol.io/extensions/auth/enterprise-managed-authorization), [Aaron Parecki on the November 2025 authorization spec](https://aaronparecki.com/2025/11/25/1/mcp-authorization-spec-update)
- [OWASP Top 10 for Agentic Applications (promptfoo summary)](https://www.promptfoo.dev/docs/red-team/owasp-agentic-ai/)
- [NIST AI Agent Standards Initiative](https://www.nist.gov/news-events/news/2026/02/announcing-ai-agent-standards-initiative-interoperable-and-secure)
- [EU AI Act omnibus agreement (Gibson Dunn)](https://www.gibsondunn.com/eu-ai-act-omnibus-agreement-postponed-high-risk-deadlines-and-other-key-changes/), [FPF timeline](https://fpf.org/blog/the-ai-act-implementation-timeline-what-changes-under-the-ai-omnibus/)
- [ISO 42001 audit evidence playbook](https://www.abileneacademy.ch/en/blog/iso-42001-audit-evidence-playbook-2026)
- [FinOps for AI](https://www.finops.org/wg/finops-for-ai-overview/), [FOCUS and AI token economics (SiliconANGLE)](https://siliconangle.com/2026/06/08/focus-specification-ai-cost-accountability-finopsx/)
- [Agent Trace](https://github.com/cursor/agent-trace/blob/main/README.md)
- [Auth0 asynchronous authorization](https://auth0.com/ai/docs/intro/asynchronous-authorization)
