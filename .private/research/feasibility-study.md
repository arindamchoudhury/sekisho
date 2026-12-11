# Feasibility study: every feature in the inventory

Can Sekisho build each of the 133 features in the
[feature inventory](feature-inventory.md), within its constraints: Rust, open
source, an **unmodified** agentgateway as the data plane, Kubernetes optional,
no licence key? This page answers that feature by feature. It is research
input, not a decision: nothing here changes the scope of any release.

**Checked on 2026-11-08** against:

- agentgateway **v1.7.0** source (git `26f5aeb`): `schema/config.md`,
  `schema/cel.md`, the protos in `crates/protos/proto/`, `crates/llm` and
  `crates/agentgateway/src/mcp`, and `examples/`;
- the [release 1 design](../superpowers/specs/2026-11-08-sekisho-release-1-design.md),
  [plan 1](../superpowers/plans/2026-11-08-plan-1-governed-gateway-core.md),
  [building on agentgateway](building-on-agentgateway.md) and the
  [spike](spike-agentgateway.md).

Claims about coding tools, Dex connectors and third-party terms were not
re-checked for this page. They are marked "confirm" where they matter.

**Status:** the six findings below were folded into the release 1 design on
2026-11-08, in sections 7, 9.1, 9.3, 9.6, 9.7, 10, 11, 12 (risks 1, 3 and
9–11) and 14. The one-provider limit stays decided; risk 9 decides whether it
can be lifted.

## Short answer

**Everything is feasible.** No feature needs a fork or patch of agentgateway.

| Verdict | Features |
|---|---|
| Yes | 100 |
| Yes, with a caveat: a spike, or a dependency Sekisho doesn't control (a coding tool, a Dex connector, MCP client support, third-party terms) | 27 |
| Reshape: the source project's version conflicts with a constraint or is already bettered in the design ([list](#features-that-need-a-different-shape)) | 6 |
| **Total** | **133** |

By mechanism: **39** use agentgateway natively or through one of its hooks
for at least part of the work, **89** are built by Sekisho outside the
gateway, **3** rest mainly on Dex, and **2** are constraints rather than work.

The expensive work isn't on the gateway side. It is hosted MCP servers,
the device agent (mostly packaging and signing), tunnels to private networks,
and keeping coding-tool adapters current.

Six findings change what the design or plans assume. They come first.

## Findings that affect the design

### 1. The credential-provider hook can't supply per-user MCP tokens

Design section 9.7 and risk 1 (section 12) name "credential provider or
token-exchange hook" for per-user tokens to remote MCP servers. At v1.7.0 the
credential provider (`credprovider.proto`, `FetchSecret`) is keyed on
`actor_spiffe_id`, a workload's SPIFFE identity, and only `substrateEgress`
uses it. It has no notion of the signed-in user. That leaves three ways, all
per target:

| Option | How | Open question |
|---|---|---|
| Token exchange to Sekisho | `backendAuth.oauthTokenExchange` on each MCP target, pointing at a Sekisho token endpoint. The subject token is the user's Sekisho JWT, and Sekisho answers with that user's stored token for that server. Results can be cached (`cache`) | Cache key must include the user and the target |
| `ext_mcp` header mutation | Sekisho's MCP hook returns `header_mutation` with the user's `Authorization` for the call | Fan-out methods (`tools/list`) list several `service_names` in one call. Can a mutation differ per target? Probably not |
| `extAuthz` + CEL | `extAuthz` returns a header, and `backendAuth.key.expression` reads it (the `traffic-token-exchange/extauthz` example) | `extAuthz` runs once per HTTP request, before the fan-out to targets |

Token exchange per target is the likeliest fit. Risk 1's spike should test it
first, and section 9.7 should stop naming the credential provider.

### 2. agentgateway can choose a provider by model, in its `llm:` block

Design section 9.3 says an agentgateway route "can't choose a provider by the
requested model", which led to "one provider per API format per environment"
**(decided while planning)**. That is true of `routes[].backends[].ai`, which
plan 1 renders. It is not true of the top-level `llm:` block:

- `llm.models[]` matches model names (wildcards allowed), each with its own
  provider, `authorization` rules (CEL), `visibility` (`public` or `internal`),
  header `matches`, `defaults`, `overrides` and `guardrails`;
- `llm.virtualModels[].routing` offers `weighted`, `failover` (priority groups,
  scored on health and latency), `conditional` (CEL) and `callout` (an outside
  service picks the model) routing.

The catch is the one the skill already records: the `llm:` block exists once
per config, with one `pathPrefix`. Per-environment routing would have to key
on something other than the path, for example a header set from the token
(`matches[].headers`) or per-model `authorization` on a token claim. Worth a
spike before plan 1b. If it works, release 1 could drop the one-provider
limit, and release 2's routing and fallbacks become mostly config. This is
the owner's call, since the limit is a decision.

### 3. MCP protected-resource metadata is native; CIMD is missing from the design

- `mcpAuthentication` serves RFC 9728 protected-resource metadata itself
  (`resourceMetadata`), with `mode: strict | optional | permissive`. Sekisho
  only needs to be the authorisation server (RFC 8414, token and registration
  endpoints).
- The MCP specification revision of 2025-11-25 prefers **Client ID Metadata
  Documents** (CIMD) over dynamic client registration. The design (9.1) only
  has DCR. Adding CIMD to plan 5 costs little, but fetching a client's metadata
  URL is an SSRF risk: allow only `https`, block private addresses and cap the
  size. Confirm which version Claude Code uses.
- **Existence oracle.** ACH's discovery documents give "no existence oracle".
  agentgateway returns 404 for a path no route matches (seen in the spike) and
  401 for a protected route, so `/env/<name>/mcp` would reveal which
  environment names exist. Fix: a catch-all `/env/` route that answers like a
  protected one.

### 4. Release 1 needs the OS keyring

Section 6 of the design forbids long-lived secrets in files on developers'
machines. The CLI's refresh token is such a secret. The design doesn't say
where it lives, and the OS keyring (the `keyring` crate: macOS Keychain,
Windows Credential Manager, Linux Secret Service) is the natural answer.
Headless Linux often has no Secret Service. A `0600` file would break the
same anti-goal, so there the user signs in again through the device flow when
a token is needed. The design (section 10) now says so; plan 4 settles the
details.

### 5. Budget overshoot can shrink, with the tokenizer

The design accepts overshoot of one request per concurrent stream, with "an
estimate-based pre-charge later". `ai.tokenize: true` makes agentgateway count
input tokens before the request goes upstream, "for more accurate rate
limits". Input tokens times the input rate, plus `max_tokens` times the output
rate, gives an upper bound to pre-charge. The cost is CPU per request. Measure
it before using it. (2026-12-03: hard caps, opt-in per budget, are now
release 1's, D284; design 9.6.)

### 6. Several "build" items are config in v1.7.0

These are native, so Sekisho only renders config and stores data:

| Native feature | Field | Inventory feature it covers |
|---|---|---|
| OpenAPI as MCP tools | `mcp.targets[].openapi` | 7: OpenAPI-described API as an MCP server |
| Tool name prefixes | `mcp.prefixMode` (`always`, `conditional`, `never`) | 6: tool curation, prefix |
| Per-target conditions | `mcp.targets[].condition` (CEL) | 6: personal virtual servers |
| Chained MCP filters | `mcpGuardrails.processors[]`: `remote` (the `ext_mcp` hook) and `expression` (CEL `reject` or `transform`), per-processor `failureMode` and `methods` | 14: chained MCP filters; 6: re-describe tools |
| PII patterns | Guardrail `regex.rules[].builtin`: `ssn`, `creditCard`, `phoneNumber`, `email`, `caSin`; `mask`, `reject` or `audit`; `scope` takes `systemPrompt`, `messages`, `toolInput`, `toolOutput` | 14: secrets and PII |
| More guardrail services | `azureContentSafety`, `bedrockGuardrails`, `googleModelArmor`, `openAIModeration`, `webhook` | 14 |
| Model limits and capabilities | Catalog `limits`, `capabilities`, `modalities` | 4: model capability info |
| Cost breakdown | CEL `llm.cost.{input,output,cacheRead,cacheWrite,reasoning}`, `llm.cachedInputTokens`, `llm.costRates` | 5: cache savings |
| Format translation | `crates/llm/src/conversion`: Chat Completions, Messages, Responses, Gemini, Bedrock, Vertex | 4: any model in any format |
| Gemini native | `/v1beta/models/{model}:generateContent`, `:countTokens` | 4: Gemini endpoint |
| Allow-listed egress | CONNECT egress proxy (`traffic-egress-proxy` example) | 7: egress rules for hosted servers |
| Copilot provider | `provider.copilot` | Not in the inventory; an extra provider |
| `extAuthz` result cache | `extAuthz.cache` (CEL keys) | Design 9.5's cache, if Sekisho wants it at the gateway |

## Legend

| Column | Values |
|---|---|
| **How** | **Native**: agentgateway does it, Sekisho writes config. **Hook**: Sekisho answers an agentgateway hook. **Build**: Sekisho builds it outside the gateway. **Dex**: Dex does the hard part |
| **Feasible** | **Yes**. **Caveat**: yes, after a spike or subject to something Sekisho doesn't control. **Reshape**: the source's version conflicts with a constraint; a different shape is feasible |
| **Effort** | Rough, for one developer who knows the codebase: **S** under a week, **M** one to four weeks, **L** more than a month. Items already in a release 1 plan show that plan instead |
| **Slot** | Where the design puts it now: **R1 (plan N)**, **R2**, **R3**, **R4**, or **—** for not in any release |

## 1. Platform and operations

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Single container to try | Build | Reshape | M | — | Sekisho needs four processes (server, agentgateway with its agent, Dex, PostgreSQL). One image with a process supervisor is possible but fights the design. Docker Compose (R1) gives the same "one command". Obot's Docker-socket mount is a root-equivalent risk; don't copy it |
| Kubernetes and Helm for production | Build | Yes | plan 8 | R1 | |
| PostgreSQL as the system of record | Build | Yes | plan 1 | R1 | An embedded-PostgreSQL option exists in Rust (`postgresql_embedded`) but downloads binaries at run time; Compose makes it unnecessary |
| High availability, backup, upgrade and monitoring guides | Build | Caveat | M | R1 (plan 8, partly) | Sekisho replicas share PostgreSQL and use `LISTEN/NOTIFY`; Dex is stateless on PostgreSQL. **Spike:** MCP sessions across agentgateway replicas. Session IDs are encrypted with `SESSION_KEY` (AES-256-GCM), so replicas sharing one key may resume each other's sessions; otherwise use `sessionAffinity` or `statefulMode: stateless` |
| Encryption of stored secrets with AWS KMS, Azure Key Vault, Google Cloud KMS | Build | Yes | M | R2 (2026-11-15) | R1 has AES-256-GCM with a supplied key. KMS fits as a key-wrapping layer; official Rust SDKs exist for all three |
| Envelope encryption of user tokens | Build | Reshape | S | R1, plan 8: data keys that name themselves (2026-11-15) | The broker's version needs AWS and DynamoDB. Generalise it: one data key per record, wrapped by the KMS or local key above |
| Separate listeners for end users and admins | Build | Yes | S | R1, plan 8: optional `SEKISHO_ADMIN_LISTEN` (2026-11-15) | Two axum listeners. Cheap; worth doing in plan 2 or 7 |
| One binary, several service modes | Build | Yes | plan 1, 11 | R1 | `sekisho` server and `gateway-agent`; a `migrate` mode is cheap |
| Edge gateway giving one origin | Native | Yes | S | — | agentgateway can route `/` and `/api` to Sekisho too (`traffic-unified-gateway` example) |
| Server version header, CLI warns on mismatch | Build | Yes | S | — | `x-sekisho-version`; fits plan 4 |
| Open source with no licence key | — | Yes | — | R1 | A constraint, not a feature |

## 2. Identity and sign-in

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| OIDC sign-in through an external identity provider | Dex | Caveat | plan 2 | R1 | Risk 7: Dex's connector and session APIs are behind feature flags |
| SCIM provisioning and deprovisioning | Build | Yes | M | R2 | Sekisho is the SCIM 2.0 server (Dex has no SCIM). Users and groups endpoints are small; testing against Okta, Entra and OneLogin is most of the work. SCIM users must be matched to Dex identities, by email or external ID |
| Identity-provider groups mapped to teams at login | Dex | Yes | plan 2 | R1 | ACH's default and per-group team lists are a small addition |
| Browser login and device-code login | Build | Yes | plan 2 | R1 | Sekisho's own OAuth 2.1 server, security-critical; no mature Rust server crate, so it is built on axum and a JWT library |
| Refresh tokens re-checked against the identity provider | Dex | Caveat | plan 2 | R1 | Depends on the Dex connector; some (SAML, for example) can't refresh upstream. Confirm per connector and document which can |
| Web console session with CSRF protection | Build | Yes | plan 7 | R1 | agentgateway also has a `csrf` policy |
| Roles: user, power user, admin, owner | Build | Yes | S | — | R1 has `admin` and `user`. Model roles as an extensible set now, so adding two later needs no migration |
| Offboarding: revoke every key a person owns | Build | Yes | plan 2 | R1 | |
| Trust a second identity provider for a chat front end | Native + Build | Yes | S | — | `jwtAuth.providers` takes several issuers; Sekisho maps the other issuer's `sub` or email to an existing user |
| OAuth client metadata documents and dynamic client registration | Build | Yes | plan 5 + S | R1 (DCR only) | Add CIMD (finding 3) |

## 3. Credentials for people, automation and pods

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Personal key per user, minted at login | Build | Reshape | — | R1 (as sessions) | A long-lived personal key on a laptop breaks the anti-goal on long-lived secrets. Session tokens through `sekisho token` replace it |
| Environment-scoped keys with full lifecycle | Hook | Yes | plan 1 | R1 | |
| Re-checking long-running requests every 60 s | Hook | Reshape | plan 1 | R1 (better) | Replaced by `ext_proc`, which ends streams within 2 s |
| Per-user cap on the number of keys | Build | Yes | S | — | A count check on create |
| Scoped API keys for automation | Hook | Yes | S–M | R1, plan 5b (decided 2026-11-15) | Environment keys already scope to one environment. Narrower scopes (some MCP servers only, models only) become claims checked in `extAuthz` and `mcpAuthorization` |
| Pod ServiceAccount token traded for a short-lived key | Build | Yes | M | R2 | Either Kubernetes `TokenReview` (`kube` crate) or verify the projected token as a JWT against the cluster's OIDC issuer. The JWT route works from outside the cluster too |
| Broker-issued client credentials per registered agent | Build | Reshape | S–M | R1, plan 5b, as service-account agents with keys of their own (decided 2026-11-15; first placed as covered by environment keys, reversed the same day) | Overlaps environment keys. Keep a fast hash (SHA-256 or HMAC) for high-entropy keys; Argon2id on every request would spoil `extAuthz` latency |
| Credential helper so tools fetch fresh tokens | Build | Caveat | plan 4 | R1 | Risk 8: Claude Code has `apiKeyHelper` and Pi `!command`; Codex, Gemini CLI, OpenCode and Kilo CLI each need their own way; Copilot CLI and Qwen Code read it from an environment variable. Confirm per tool |
| Keys stored in the OS keyring | Build | Yes | S | — | Needed in R1 for the CLI's refresh token (finding 4) |

## 4. Model gateway

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Provider keys held centrally | Native | Yes | plan 1 | R1 | |
| Any model in Chat, Responses and Messages formats | Native | Caveat | S | R1 (formats), — (translation) | `crates/llm` translates between formats, so Claude Code could use an OpenAI model. Fidelity of tool use, thinking and prompt caching across a translation needs testing per pair |
| Gemini-native endpoint | Native | Yes | plan 1 | R1 | |
| Model list scoped to the caller | Native or Build | Yes | S | R1 | agentgateway serves `/v1/models` (`llm.discovery`); unclear whether it filters by authorisation. If not, route `…/v1/models` to Sekisho's API |
| Per-group model access, wildcards, default-model aliases | Native | Yes | S | R1 (access), — (aliases) | Environments give access; `llm.models` names take wildcards; aliases are `virtualModels` |
| Routing with weights, fallbacks, time-to-first-token timeouts | Native | Caveat | M | R2 | `virtualModels.routing` has weighted and failover. No timeout on time to first token was found, only route `timeout` and failover scoring. Depends on finding 2 |
| Claude subscription pass-through | Native | Caveat | S | — | Mechanically `backendAuth.passthrough`, but release 1 strips client credentials, so it would be a per-model exception. **Confirm Anthropic's consumer terms** before building it. No cost data, so budgets don't apply |
| Model capability info (context and output limits) | Build | Yes | S | — | From the catalog's `limits` and `capabilities` |
| Stripping client attempts to bypass controls | Native + Hook | Yes | plan 1 | R1 | Headers by `requestHeaderModifier`. Body fields by CEL `authorization` on parsed `llm` fields; `extAuthz.includeRequestBody` works but buffers large prompts |
| Model aliases resolved centrally | Native | Yes | S | — | `virtualModels`, or `params.model` on a model entry |

## 5. Spend control

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| USD budgets per person | Hook | Yes | plan 1 | R1 | Proven in the spike |
| Pooled USD budget per environment | Hook | Yes | plan 1 | R1 | |
| USD budget per key | Hook | Yes | plan 1 | R1 | |
| Budgets per group, per person within a group; tokens or requests; admin exemption | Hook | Yes | S each | R1 (USD, windows) | Other metrics are more descriptors on the same rate-limit hook (`llm.inputTokens`, `llm.outputTokens`, a count of 1). Group budgets map onto environments' access groups |
| Default budget seeded at first login | Build | Yes | S | — | |
| Budget shown to the user, with projection | Build | Yes | plan 4, 7 + S | R1 (no projection) | A projection is arithmetic on the window |
| Usage at list rates, cache savings estimated | Native + Build | Yes | S | — | Savings = `llm.cachedInputTokens` × (input rate − cache-read rate), all in CEL. ACH charges for this |

## 6. MCP gateway

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| One governed endpoint per MCP server | Native | Yes | S | — | R1 combines servers per environment; a route per server is one more route each |
| Virtual MCP servers, shared or personal | Native | Yes | M | R1 (shared) | Shared ones are environments. Personal ones: the user's choice stored in Sekisho, applied with `mcp.targets[].condition` or the MCP hook |
| Tool curation: disable, rename, re-describe, prefix | Native + Hook | Caveat | M | R1 (disable) | Disable is `mcpAuthorization`; prefix is `prefixMode`; re-describe is a `transform` on `tools/list`. **Spike** rename: agentgateway routes `tools/call` by name before the hook runs, so a rename has to keep the target prefix and be mapped back in a request `transform` |
| Layered access: catalog → virtual server → profile → user → key | Build | Yes | M | R1 (environment + allow-list) | Sekisho's policy model, compiled to `mcpAuthorization` CEL |
| Catalog entries pinned to a snapshot | Build | Yes | plan 3 | R1 | |
| Tool search for very large tool sets | Build | Caveat | L | — | Not in agentgateway (it passes Anthropic's own tool-search tool types through, nothing more). A Sekisho meta-server would have to proxy calls back through the gateway to keep policies. Claude Code already defers tool definitions on the client, so the value is lower than it was |
| Tunnels to MCP servers on private networks | Build | Caveat | L | — | `backendTunnel` is an outbound CONNECT proxy, not a reverse tunnel. Options: document Tailscale or NetBird (agentgateway has examples for both), or build a connector that dials out from the private network. Not planned |
| Per-user OAuth to MCP servers | Native + Hook + Build | Caveat | plan 5 | R1 | Risk 1. Not through the credential provider (finding 1) |
| MCP servers sign the user in themselves (discovery documents) | Native + Build | Yes | plan 5 | R1 | `mcpAuthentication.resourceMetadata`; plus the existence-oracle fix (finding 3) |
| Built-in MCP tester | Build | Yes | M | — | A UI page with an MCP client (`rmcp`, the official Rust SDK, server-side; or the TypeScript SDK in the browser), going through the gateway |
| MCP Registry API for catalogs | Build | Yes | S–M | — | Read endpoints of the official MCP Registry API over Sekisho's catalog. That API is still moving; pin a version |

## 7. Hosted MCP servers

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Run `npx`, `uvx` and container servers as Docker containers or Kubernetes workloads | Build | Caveat | L | R2 | `bollard` (Docker) and `kube` (Kubernetes). Each stdio server can run behind agentgateway's own `stdio` target inside its workload, so no bridge code is needed. Docker mode needs the Docker socket, which is root-equivalent: make it opt-in |
| Any OpenAPI-described HTTP API as an MCP server | Native | Yes | S | — | `mcp.targets[].openapi`; no workload needed, so it could be a catalog kind in R1 |
| Egress rules for hosted servers | Native + Build | Caveat | M | R2 | Kubernetes `NetworkPolicy` (needs a CNI that enforces it), plus agentgateway as an allow-listed CONNECT egress proxy. Docker: an internal network plus the same proxy |
| Scheduling controls | Build | Yes | S | R2 | Node selectors, tolerations and resources in Kubernetes; only limits in Docker |

## 8. Agent-to-agent (A2A)

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| A2A agents behind the same gateway | Native | Yes | plan 5 | R1 | `a2a` policy (`traffic-a2a` example) |

## 9. Catalogs and registries

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Skills registry from Git, synced hourly | Build | Yes | plan 3 | R1 | Git through `gix` (pure Rust) or `git2` (libgit2) |
| Per-skill or per-source access policies | Build | Yes | S | — | Environments already scope skills; per-skill rules on top are small |
| MCP catalog from Git, stable connection URLs | Build | Yes | plan 3 | R1 | |
| Plugin, skill, prompt and artifact resources | Build | Yes | plan 3 | R1 (artifacts R2) | |
| Marketplaces resolved by name (`name@marketplace`) | Build | Yes | plan 3 | R1 | As `name@source` |
| Content sources: GitLab, Bitbucket, S3, GCS, HTTP, OCI | Build | Yes | S each | — | Git hosts work through Git. `object_store` (S3, GCS, Azure), `reqwest`, `oci-client` |
| Private-repo credentials held centrally | Build | Yes | plan 3 | R1 | |
| Packages that depend on other packages | Build | Caveat | M–L | Not planned (2026-11-15) | A resolver (the `pubgrub` crate) and lock entries. No shared format for skill or plugin dependencies exists; APM's manifest is the only one |
| Registry proxy and air-gapped installs | Build | Yes | M | R1 without a proxy of Sekisho's own (2026-11-15) | A natural fit: Sekisho already holds pinned content, so the CLI can fetch everything from Sekisho. With internal Git mirrors as sources, nothing needs the internet |

## 10. Environments

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| One bundle per team, with status | Build | Yes | plans 1, 3 | R1 | |
| Notice and description per environment | Build | Yes | plan 1 | R1 | |
| Model, MCP and agent groups expanded at reconcile | Build | Yes | S | — | Named groups of catalog entries |
| Environments listed and searched by contents | Build | Yes | plan 4 + S | R1 (list) | |
| Group profiles granting models, budgets and guardrails | Build | Yes | plans 1–3 | R1 | Environments with access groups cover it; importing Obot's profiles is R2 |

## 11. Delivery to coding tools

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| One command loads an environment | Build | Yes | plan 4 | R1 | `sekisho use`; a `launch` that starts the tool with the environment set is S |
| Per-item diff on update; uninstall one item | Build | Yes | plan 4 + S | R1 (diff, whole environment) | |
| Coding tools reached | Build | Caveat | S–M per tool | R1 (eight since 2026-11-10: Copilot CLI, Pi, Qwen Code and Kilo CLI added) | Writing an adapter is the small part. Tools change their file formats often, so the cost is upkeep and tests per tool version. Credential refresh differs per tool (risk 8) |
| Kinds of content (instructions, prompts, agents, skills, hooks, commands, plugins, MCP, LSP) | Build | Caveat | S per kind and tool | R1 (most) | Keep a compatibility matrix per target, as APM does |
| Plugin content namespaced per plugin | Build | Caveat | plan 4 | R1 | Native in Claude Code; other tools need prefixes or folders |
| Headless install for CI and init containers | Build | Yes | plan 4 | R1 | |
| Local mode without a server | Build | Yes | M | R2 (2026-11-15) | Delivery only, from a local folder or Git; no gateway, budgets or audit |
| OpenCode install manifest and per-user config served by the gateway | Build | Yes | S | — | Fits plan 4 |
| Bootstrap skill that teaches the agent the CLI | Build | Yes | S | — | Cheap; fits plan 4 |

## 12. Package integrity and supply chain

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Lock file with content hashes and commit pins | Build | Yes | plan 4 | R1 | |
| Scanning for hidden Unicode | Build | Yes | plan 4 | R1 | |
| SBOM export (CycloneDX, SPDX) | Build | Yes | S | R3 (2026-11-15) | `cyclonedx-bom` crate; SPDX is JSON |
| Drift detection | Build | Yes | plan 4 | R1 | |
| Path-traversal, symlink and collision protection | Build | Yes | plan 4 | R1 | |
| Org policy for allowed sources; child policies only tighten | Build | Yes | M | Not planned (2026-11-15) | Enforced at catalog sync on the server and by a `sekisho check` command in CI |
| Archive size caps | Build | Yes | plan 4 | R1 | |

## 13. Identity delegated to backends

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Signed identity token minted per backend request | Native + Build | Yes | M | R3 | `oauthTokenExchange` to a Sekisho token endpoint that signs an Ed25519 JWT; keys rotate through Sekisho's JWKS. `jwtSign` alone can't do it (fixed claims only) |
| Consent step before an MCP backend exposes tools | Hook | Caveat | M | R3 | The MCP hook refuses `tools/list` until consent, pointing at a consent page through URL-mode elicitation (MCP 2025-11-25). Confirm client support |
| User consents once per agent and service; encrypted vault | Build | Yes | M | R3 | Reuses R1's MCP token vault |
| RFC 8693 token exchange at the gateway | Native | Yes | S | R3 (maybe R1) | `backendAuth.oauthTokenExchange`; R1 may use it for finding 1 |
| Impersonation rules for trusted bridges | Build | Yes | M | R3, with consent flows (2026-11-15) | Sekisho's token endpoint accepts an `actor_token` and checks a CEL rule (`cel-interpreter` crate; agentgateway's CEL fork isn't published) |
| Several agents sharing one upstream OAuth client | Build | Yes | S | R1 | One client registration per MCP server in the vault |

## 14. Content guardrails and filters at the gateway

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Secrets and PII detection; third-party services | Native | Yes | S–M | R3 | Built-in PII patterns (finding 6). Secrets need custom patterns, for example rules ported from gitleaks. Presidio through `webhook` |
| LLM judge policies on prompts and tool calls | Hook + Build | Yes | M | R3 | A `webhook` guardrail calls a Sekisho judge, which calls a model through agentgateway, charged to a system budget rather than the user |
| Guardrails per profile with CEL conditions and sampling | Native + Build | Caveat | M | R3 | Guardrails attach per route and per model, with `scope`. No condition or sampling field was found; sample inside the webhook |
| Chained MCP filters, each step audited | Native + Hook | Yes | S–M | R3 | `mcpGuardrails.processors`. Sekisho records the steps it runs; agentgateway's traces show the rest |
| Team-scoped LiteLLM guardrails | — | Reshape | — | — | No LiteLLM. Per-environment agentgateway guardrails replace it, with no Enterprise licence |
| NeMo and Invariant guardrail libraries | Hook | Caveat | M each | — | Through `webhook` adapters. Each adds a Python service to run; keep optional. Confirm each project's current status |

## 15. On the developer's machine

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Device enrolment and inventory, deployable through MDM | Build | Caveat | L | R4 | The Rust agent is the easy part. Signed installers are not: Apple notarisation needs an Apple Developer account, and Windows needs a code-signing certificate. agentgateway's `microsoft-intune` example shows a verification-only start |
| Tool-call allow-lists through agent hooks | Build | Caveat | M per tool | R4 | Claude Code's `PreToolUse` hooks; other tools differ. A cheaper first step is each tool's own managed settings (permission deny rules in Claude Code's `managed-settings.json`). Confirm per tool |
| Policies in Rego | Build | Yes | M | R4 | `regorus` (Microsoft's Rust Rego interpreter) runs Rego with no WebAssembly step. Or use CEL, as agentgateway does: one policy language across Sekisho. Choose before R4 |
| Decisions: allow, modify, block, warn, require review | Build | Caveat | S | R4 | Limited by each tool's hook protocol; Cupcake can only modify input in two tools |
| Signals from external programs | Build | Yes | S–M | R4 | Policy that runs programs is itself a risk; allow-list the programs |
| Built-in rules | Build | Yes | S each | R4 | |
| Machine-wide policies projects can't override | Build | Yes | S | R4 | Tools' system-level config. Confirm per tool |
| Policy registry for rule sets | Build | Yes | S | R4 | Rule sets as catalog entries, delivered by `sekisho use` |
| Local tool calls recorded alongside gateway traffic | Build | Caveat | S–M | R3–R4 | Claude Code can export OpenTelemetry events, so it can point at Sekisho's OTLP receiver with no device agent. Other tools: confirm, or use hooks |

## 16. Human approval of risky actions

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Central approval queue for tool calls | Hook + Build | Caveat | M–L | R3 | The MCP hook can hold or refuse `tools/call`. Holding for minutes runs into client timeouts. Refusing with "approval pending" and letting the agent retry is safer; URL elicitation can point the user at the approval page. Argument patterns become CEL or JSON matchers |
| "Require review" decision in local policy | Build | Yes | S | R4 | Maps to Claude Code's `ask` permission decision; confirm for other tools |

## 17. Audit, usage and observability

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| MCP request and response audit | Native + Build | Yes | plan 6 | R1 | OTLP traces from agentgateway; R1 records no contents |
| Model request audit with tokens and cost | Native + Build | Yes | plan 6 | R1 | |
| Correlated audit across MCP, models, devices and sessions | Build | Caveat | M | R3 | Needs a key shared by all events: a session ID the client sends, or trace context. Confirm what each tool sends |
| Scheduled audit export | Build | Yes | S | — | To S3, GCS or Azure through `object_store` |
| Traces and session waterfalls | Build | Yes | M | — | PostgreSQL holds spans at small scale; past that, forward OTLP to Tempo, Jaeger or Langfuse. ACH charges for this |
| Conversation classification into work categories | Build | Caveat | M | — | Needs prompt contents (R1 records none) and a model call per conversation. A privacy decision first |
| Structured decision telemetry for a SIEM | Build | Yes | S | — | OTLP logs or JSON lines |
| Prometheus metrics and alert rules | Native + Build | Yes | S | — | agentgateway exposes metrics (`statsAddr`); Sekisho adds its own. Worth shipping in R1's Helm chart |
| Audit content restricted by role | Build | Yes | plan 6 | R1 (own events) | |

## 18. Policy as code

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Every object a Kubernetes resource, through GitOps | Build | Reshape | M–L | — | As ACH's only mode it breaks "Kubernetes optional". As an option it works: a `kube` controller whose resources reuse the `sekisho/v1alpha1` schema. R1's Git mode already gives GitOps without Kubernetes |
| MCP and skill catalogs and virtual servers from Git | Build | Yes | plan 3 | R1 | Environments from Git too (Git mode), which Obot lacks |
| Package manifests and org policy in Git, enforced in CI | Build | Yes | M | R1: `sekisho check` (2026-11-15) | `sekisho check` |
| Policies as Rego files in the repo | Build | Yes | S | R4 | With the device agent |

## 19. Interfaces

| Feature | How | Feasible | Effort | Slot | Notes |
|---|---|---|---|---|---|
| Admin console | Build | Yes | plan 7 | R1 | |
| End-user console | Build | Yes | plan 7 | R1 | |
| CLI for users and admins | Build | Yes | plan 4 | R1 | Admin commands beyond `keys` are not listed in R1 |
| Branding | Build | Yes | S | — | Logo, name and colours in settings |

## Features that need a different shape

| Feature | Conflict | Feasible shape |
|---|---|---|
| Single container to try | Four processes; Docker-socket risk | Docker Compose (R1) |
| Envelope encryption of user tokens | AWS-only | Data keys wrapped by a local or KMS key |
| Personal key per user | Long-lived secret on laptops | Session tokens through `sekisho token` (R1) |
| Re-checking requests every 60 s | Already bettered | `ext_proc` within 2 s (R1) |
| Team-scoped LiteLLM guardrails | No LiteLLM; Enterprise licence | agentgateway guardrails per environment |
| Every object a Kubernetes resource | Kubernetes optional | Git mode (R1), and an optional controller later |

## The expensive items

| Item | Effort | Why |
|---|---|---|
| Hosted MCP servers (with egress and scheduling) | L | Workload lifecycle on two runtimes, isolation, and the Docker-socket question |
| Device agent | L | Three operating systems, signed installers, and each coding tool's hook protocol |
| Tunnels to private networks | L | A new networking component; Tailscale or NetBird may be enough |
| Tool search | L | A meta-server that keeps gateway policies; lower value now clients defer tools |
| Coding-tool adapters beyond four | S–M each | Upkeep as tools change formats |
| Human approval queue | M–L | The UX of approvals against client timeouts |
| Kubernetes-resource mode | M–L | A second source of truth beside the UI and Git mode |

## Spikes

| Spike | Where now |
|---|---|
| Per-user MCP tokens through per-target token exchange (finding 1) | Design risk 1, rewritten |
| Choosing a provider by model per environment with the `llm:` block (finding 2) | Design risk 9 |
| MCP sessions across agentgateway replicas with a shared `SESSION_KEY` | Design risk 10 |
| The catch-all route that closes the existence oracle (finding 3) | Design risk 11 |
| Whether Claude Code registers with CIMD or DCR (finding 3) | Design risk 3, extended |
| Tool rename through `mcpGuardrails` transforms, round trip `tools/list` → `tools/call` | Not in the design: tool curation beyond allow-lists is after release 1 |
| `ai.tokenize` cost per request, before pre-charging budgets (finding 5) | Design 9.6 says to measure it first. Pre-charging was after release 1; since 2026-12-03 (D284) a budget can be a hard cap in release 1, plan 6, after a spike |

## Cheap items that would fit release 1

The OS keyring (finding 4) and CIMD (finding 3) are now in the design as our
calls. The rest are all S and not decided; each needs the owner's yes and a
section 14 entry:

- OpenAPI-described APIs as an MCP catalog kind (native);
- the server version header and the CLI's mismatch warning;
- a bootstrap skill delivered with every environment;
- a per-user cap on environment keys;
- separate listeners for the API and admin endpoints;
- Prometheus metrics in the Helm chart.
