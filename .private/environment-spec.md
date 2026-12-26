# Environment format and compiler

> **Superseded (2026-11-08).** This is the environment format and compiler
> output of the first, compiler-only idea for Sekisho. The approved
> [release 1 design](superpowers/specs/2026-11-08-sekisho-release-1-design.md)
> replaces it:
>
> - the API's JSON is defined in plan 1, and the YAML format in plan 3. The
>   current YAML also says `kind: Environment`, but its fields differ: see
>   [Environments and keys](../docs/environments-and-keys.md#yaml);
> - budgets are USD objects per person, agent, environment or key, not token
>   limits;
> - routes go through Sekisho's hooks (`extAuthz`, rate limit, `ext_proc`);
> - delivery is built into Sekisho rather than generated as APM packages.
>
> Kept as history; don't build from it. The `examples/` files it links to were
> removed on 2026-11-08 and aren't in this repository's Git history, so those
> links are dead.

Sekisho has two input files and three kinds of output. The compiler is a pure
function: same inputs, same outputs, no network access.

| Input | Who edits it | Example |
|---|---|---|
| `sekisho.yaml` (one per install) | Platform team | [examples/sekisho.yaml](../examples/sekisho.yaml) |
| `environments/<name>.yaml` (one per team) | The team, reviewed by the platform team | [examples/environments/data-team.yaml](../examples/environments/data-team.yaml) |

| Output | Consumed by | Example |
|---|---|---|
| `agentgateway.yaml` (all environments) | agentgateway | [examples/expected/agentgateway.yaml](../examples/expected/agentgateway.yaml) |
| `apm/<name>/apm.yml` (one per environment) | `apm install` on developer machines and CI | [examples/expected/apm/data-team/apm.yml](../examples/expected/apm/data-team/apm.yml) |
| `apm-policy.yml` | APM, as the organisation policy | [examples/expected/apm-policy.yml](../examples/expected/apm-policy.yml) |

## Platform file (`kind: Platform`)

| Field | Meaning |
|---|---|
| `spec.gateway.url` | Public base URL of agentgateway. Every environment's routes hang off it. |
| `spec.gateway.port` | Port agentgateway listens on. |
| `spec.identity.issuer`, `audience`, `jwksUrl` | How agentgateway validates sign-in tokens. |
| `spec.identity.groupsClaim` | Token claim holding the user's groups. Default `groups`. |
| `spec.providers.<name>.apiKeyEnv` | Environment variable that holds the provider key on the gateway. Clients never see it. |
| `spec.models[]` | `name` and `provider` of every model the gateway offers. Environments can only allow names from this list. |
| `spec.packages.allowedSources` | Package sources APM may install from (glob patterns). |
| `spec.packages.mcpTransports` | MCP transports APM may configure. |

## Environment file (`kind: Environment`)

| Field | Required | Meaning |
|---|---|---|
| `metadata.name` | yes | Lowercase, `[a-z0-9-]`, unique. Becomes part of every route path. |
| `metadata.description` | no | Shown in the APM package and CLI. |
| `spec.access.groups` | yes | Identity-provider groups whose members may use this environment. |
| `spec.targets` | yes | Coding agents to install packages for. Any APM target slug (`claude`, `codex`, `cursor`, `gemini`, `opencode`, …). |
| `spec.models.allow` | yes | Gateway model names this environment may call. |
| `spec.mcpServers[]` | no | `name`, `url`, optional `tools` allow-list. Omitting `tools` allows every tool. |
| `spec.skills[]`, `spec.plugins[]` | no | APM dependency strings: `owner/repo[/path]#<tag or commit>`. A ref is required (see rules). |
| `spec.limits.perUser` | no | Token allowance per person over `window`. |
| `spec.limits.team` | no | Token allowance shared by everyone in the environment over `window`. |
| `spec.ciKeys[]` | no | `name`, `keyHash` (`sha256:<hex>`; the raw key lives in your secret store), optional `budget` (`usd`, `window`, `onExceeded: block` or `audit`). |

## What the compiler generates

Each environment gets three gateway routes under `/env/<name>/`, so access,
limits and budgets attach to the environment, not to the model:

| Route | Who calls it | Authentication |
|---|---|---|
| `/env/<name>/anthropic` | Signed-in people (Claude Code and other agents) | SSO token (`jwtAuth`, strict) |
| `/env/<name>/ci/anthropic` | CI jobs and bots | API key (`apiKey`, strict) |
| `/env/<name>/mcp` | MCP clients in every agent | SSO token (`jwtAuth`, strict) |

Field by field:

| Environment field | agentgateway output | APM output |
|---|---|---|
| `access.groups` | `authorization` rule on the people and MCP routes: `require: jwt.groups.exists(g, g in [...])` | — |
| `models.allow` | `authorization` rule on the AI backend: `require: llm.requestModel in [...]`; `allowedModels` on each CI key | — |
| `mcpServers[].url` | One `mcp` backend target per server on the MCP route | One self-defined MCP entry pointing at `/env/<name>/mcp` |
| `mcpServers[].tools` | `mcpAuthorization` rule: `mcp.tool.name in [...]` | — |
| `skills`, `plugins` | — | `dependencies.apm` entries, unchanged |
| `targets` | — | `targets` |
| `limits.perUser` | `localRateLimit`, `type: tokens`, `key: jwt.sub` | — |
| `limits.team` | `localRateLimit`, `type: tokens`, constant key `"<name>"` | — |
| `ciKeys[]` | `apiKey.keys[]` with `keyHash`, `metadata`, `allowedModels`, `budgets` (USD, rolling window, Block or Audit) | — |
| Platform `packages.*` | — | `apm-policy.yml` allow lists |

The people and CI routes strip their `/env/<name>/…` prefix (`urlRewrite`), so
the provider sees its normal API paths.

## Rules the compiler enforces

- Every skill and plugin must carry a tag or commit ref. Branches are refused,
  so an environment can't change without a reviewed commit. (ACH accepts
  branch refs; its demo skills track `main` and refresh hourly.)
- Every model in `models.allow` must appear in the platform's `spec.models`.
- `ciKeys` take a hash only; the compiler refuses anything that looks like a
  raw key.
- Environment names must be unique, and routes must not overlap.

## Developer flow

```bash
sekisho login                 # device-flow sign-in with the identity provider
sekisho use data-team         # apm install the environment + point agents at the gateway
claude                        # Claude Code now talks to /env/data-team/anthropic
```

`sekisho use` sets the agent's model base URL to the environment's route
(for Claude Code, `ANTHROPIC_BASE_URL=https://agents.example.com/env/data-team/anthropic`)
and its credential helper to `sekisho token` (Claude Code's `apiKeyHelper`),
so tokens are fetched fresh and never written into config files.

## Verification status

- `examples/expected/agentgateway.yaml` **validates** against agentgateway's
  published config schema (`schema/config.json` on `main`, 2026-11-08).
  Eight deliberate mistakes (wrong field names, invalid enum values) were each
  rejected, so the check is real.
- `examples/expected/apm/data-team/apm.yml` and `apm-policy.yml` were checked
  **by hand** against APM's manifest and policy documentation, not with the
  APM CLI.
- Nothing has been run against a live gateway or agent yet.

## Open questions (check at runtime before building)

1. **Is `llm.requestModel` available to a backend `authorization` rule?** The
   CEL docs say `llm` is present only with an `ai` backend, which is why the
   model rule sits on the backend, not the route. Needs a live test.
2. **Does agentgateway's CEL support the `exists` macro** used in the group rule?
   If not, the compiler emits one `||` clause per group.
3. **MCP authentication in clients.** The APM entry sends
   `Authorization: Bearer ${SEKISHO_TOKEN}`. APM resolves `${VAR}` differently
   per target, and some targets resolve it at install time, which would write a
   short-lived token into a file. The alternative is agentgateway's
   `mcpAuthentication`, which lets each MCP client run OAuth itself. Decide per
   target.
4. **Rate limits across replicas.** `localRateLimit` buckets are per gateway
   replica. Running more than one replica needs `remoteRateLimit` and a
   rate-limit service.
5. **Tool names when several MCP servers share a route.** agentgateway may
   prefix tool names with the target name; the compiler must emit
   `mcpAuthorization` rules with the names the gateway actually exposes.
6. **SaaS MCP servers** (GitHub, Linear and so on) need per-user tokens. That's
   the Agentic Identity Broker phase, through `backendAuth.oauthTokenExchange`;
   not in this draft.
