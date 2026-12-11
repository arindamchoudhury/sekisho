# Building Sekisho on agentgateway

Can Sekisho use [agentgateway](https://github.com/agentgateway/agentgateway) as
its gateway and add its own features on top? Checked on **2026-11-08** against
agentgateway v1.7.0 (`main` branch source, protos and config schema).

## Short answer

Yes. agentgateway is built to be driven by an outside control plane, and it has
a published hook for nearly every place Sekisho needs its own logic. Sekisho
would be the control plane (API, UI, database, environments, keys, budgets,
catalogs), and an unmodified agentgateway would carry the traffic.

## How Sekisho can configure it

| Option | How | Trade-off |
|---|---|---|
| **Config file** | Sekisho writes agentgateway's local YAML file; agentgateway watches it and reloads | Simplest. The file format is the user-facing API with a published JSON schema, so it is likely the most stable. One file per gateway; whole-file rewrites |
| **xDS control plane** | agentgateway connects to Sekisho (`xdsAddress`, `xdsAuthToken`) and receives incremental updates over the xDS transport protocol | Scales to many gateways and frequent changes. Uses agentgateway's own resource types (`crates/protos/proto/resource.proto`), not Envoy's. This is how agentgateway's own Go Kubernetes controller configures it |
| **Embed its crates** | Link agentgateway's Rust crates into Sekisho's binary | Not recommended: the crates aren't published on crates.io and are internal to its workspace |

From agentgateway's architecture notes: xDS "allows the proxy to be configured
by a remote control plane", and its resource types are designed so that "the
control plane is greatly simplified", with translations that are "trivial
mechanical operations".

**Recommendation (my call):** start with the config file, move to xDS when
Sekisho manages many gateways or needs live updates at scale. Both map onto the
same internal representation inside agentgateway. The spike confirmed the
config file works: changes went live in about 1 s without restarts. The
release 1 design delivers the file through a small Sekisho gateway agent next
to each agentgateway.

## Where Sekisho plugs in its own logic

| Sekisho needs | agentgateway hook | Notes |
|---|---|---|
| Key lifecycle (suspend, revoke, expiry), environment access, budget pre-check | `extAuthz` (gRPC or HTTP) | Called per request; Sekisho answers allow or deny |
| Dollar budgets for signed-in people | `remoteRateLimit` to record spend, plus `extAuthz` to refuse when over budget | **Proven in the [spike](spike-agentgateway.md)**, replacing the `extProc` idea first listed here. A descriptor of `type: tokens` with `cost: int(llm.cost.total * 1000000.0)` makes agentgateway report each request's exact catalog cost in micro-USD after it finishes. agentgateway's own USD budgets apply to API keys only |
| Ending a running stream when its key is revoked | `ext_proc` on streamed responses | **Proven in the spike**: the stream was cut about 1 s after revocation. `extAuthz` alone only stops the next request |
| Shared rate limits across gateway replicas | `remoteRateLimit` (Envoy rate-limit protocol, `rls.proto`) | Sekisho can implement the service |
| MCP tool policies, argument checks, human approvals | `ext_mcp.proto`: `CheckRequest` and `CheckResponse` | MCP-aware hook: sees the JSON-RPC method, target servers, params and headers; can pass, rewrite params, reject, or add headers |
| Per-user third-party tokens (identity broker style) | `backendAuth.oauthTokenExchange` on each MCP target, to a Sekisho token endpoint; fallback: `ext_mcp` header mutation | Not `CredentialProvider` (`FetchSecret`): it is keyed on a workload's SPIFFE identity (`actor_spiffe_id`) and used only by `substrateEgress`, so it can't pick a user's token. Corrected after the [feasibility study](feasibility-study.md) read the proto |
| ACH-style signed identity token per backend | `backendAuth.oauthTokenExchange` (RFC 8693) to a Sekisho token endpoint | The built-in `jwtSign` only adds fixed claims, so per-user tokens need Sekisho as the token endpoint |
| Per-request routing, access and limits | CEL expressions on JWT claims, request and model | Native |

Already native in agentgateway, so Sekisho doesn't build them: model routing
and failover, MCP multiplexing and per-tool rules, A2A, guardrails (regex,
OpenAI moderation, Bedrock Guardrails, Model Armor, webhooks), JWT, OIDC and API
keys, token exchange, OpenTelemetry, and a Kubernetes Gateway API controller.

## What Sekisho still builds outside the gateway

- Admin and user UI, API and PostgreSQL store
- Environments, keys, budgets for people, teams and identity-provider groups
- Catalogs and registries: MCP servers, skills, plugins, prompts, artifacts
- Delivery to coding tools (hydrate, APM-style packaging and lock files)
- Hosted MCP servers in isolated workloads (agentgateway can launch stdio
  servers itself, but not isolate them)
- Device agent with per-action rules (Cupcake-style)
- Audit store and usage views

## Risks

- **The xDS contract moves fast.** `resource.proto` had about 50 commits in the
  three months to 2026-11-08 (100 or more in six). Generate Sekisho's xDS code
  from agentgateway's protos and pin each Sekisho release to tested
  agentgateway versions.
- **Callouts add latency and a dependency.** `extAuthz` and `ext_mcp` put Sekisho
  on the request path, so Sekisho must be highly available, cache decisions, and
  choose fail-closed or fail-open per hook.
- **One vendor drives it and sells a competing control plane** (checked
  2026-11-09; design risk 13). Most top contributors work at Solo.io. One of
  them wrote 419 of the 854 commits in the three months to 2026-11-09, about
  53% of the 797 not made by bots. Solo.io's closed Solo Enterprise for
  agentgateway gained a standalone mode on 2026-09-10. It has a management
  UI, a database-backed config store, MCP server registration, token budgets,
  spend attribution and MCP tool fingerprinting, which is close to Sekisho's
  own scope. A review by TrueFoundry, a competitor of Solo.io, lists the
  budget resource, the cost UI, global rate limiting and on-behalf-of
  identity as enterprise-only. So upstream is unlikely to grow into Sekisho's
  space in the open-source edition. The real risk is the reverse: a feature or
  hook Sekisho uses could be deprecated or move to the commercial edition.
  Mitigation (design section 9.4):
  - agentgateway-only formats stay in the rendered config and `ext_mcp`;
  - `extAuthz`, the rate-limit service and `ext_proc` speak Envoy's
    protocols, so they should also work behind Agent Router (formerly Envoy
    AI Gateway, Apache-2.0, 1.0 in June 2026). That is untested;
  - each version bump checks for features leaving the open-source edition.
- **Release pace:** monthly minor releases (v1.0.1 in March, v1.7.0 on
  2026-10-27). v1.5.0 had four breaking changes. Hosted as a Linux
  Foundation project (LF Projects, LLC); see the vendor risk above for who
  writes it.
