# Sekisho

Sekisho is an open-source control plane for coding agents such as Claude Code,
Codex, Gemini CLI and OpenCode. It decides which models, MCP servers, skills
and plugins each team's agents get, keeps the provider keys, caps spend, and
records what happened.

The name comes from the *sekisho* (関所), the checkpoints on Japan's Edo-period
highways, where guards checked each traveller's papers and decided who passed
and what they carried.

> **Status:** release 1 is being built, and isn't ready to use yet. Its first
> three parts work and are tested end to end against agentgateway v1.8.1
> ([with six fixes](https://github.com/arindamchoudhury/agentgateway/tree/sekisho/v1.8.1)) and
> Dex v2.46.1. **Sign-in:** people sign in through Dex, with local accounts
> (the first admin is made on `/setup`) or an identity provider's connector,
> and get one-hour session tokens that work on the gateway like environment
> keys; admins manage people, groups, local accounts and connectors through
> the API; offboarding ends a person's sessions and running streams, revokes
> their keys and hands what they own to a new owner, in one step. **The model
> gateway:** an admin API for providers, models, environments, environment keys
> and dollar budgets; gateway configuration live in under a second; key and
> budget checks on every request, with spend recorded at the admin's prices
> (or else the gateway's catalog price) and an estimate charged for answers
> without the provider's usage; and running streams cut about a second after
> a key is revoked. Providers can be Anthropic, OpenAI, Gemini, Amazon Bedrock, Azure
> (Azure OpenAI, or Claude on Foundry) or any OpenAI-compatible endpoint,
> such as an open-weight host (Scaleway, Groq, DeepSeek, an Ollama server;
> twelve hosts come as presets), with an API key, AWS access keys, an Entra
> service principal or the gateway's own cloud identity. An environment can
> mix models from any providers, and every coding tool reaches each of them
> through its own API, passed through or translated; Sekisho refuses a model
> the environment doesn't list, or one the tool's API can't reach. Tested
> with 3,000 environments. **Catalogs:** admins add Git repositories of MCP
> servers, A2A agents, skills, plugins (APM bundles checked), prompts and
> toolkits, Obot's catalogs among them; each sync is pinned to a commit, with
> image digests and agent cards pinned too, and updates wait for an admin's
> apply; entries have owners and can be quarantined. Environments list
> entries and toolkits, default models and labels, as JSON or YAML, and can
> be kept in Git, with changes proposed as GitHub pull requests. **The CLI:**
> `sekisho login`, `token`, `env list` and `keys`; `sekisho use` and
> `uninstall`, which install an environment's models, local MCP servers,
> skills, plugins, prompts and instructions into a folder or the user's own
> config for all eight coding tools, checked before anything is written,
> several environments side by side; `sekisho run`, which starts a tool
> behind a local proxy that keeps its token fresh; `sekisho status`; and
> `sekisho check` for catalog repositories in CI. Each of the eight tools
> is tested end to end, installed by `sekisho use` and calling its default
> model through the gateway, at the versions [the CLI's page](docs/cli.md#the-tools-tested-end-to-end)
> lists. **MCP and A2A:** each environment has one endpoint through the
> gateway for its remote MCP servers, where people use their own accounts
> (connected once, kept sealed, capped to the scopes an admin allows, and
> never shown to the tool); each of the eight tools signs in to it with its
> own flow, or through `sekisho mcp` over SSH and in CI; `sekisho
> connections` connects and lists accounts. Each A2A agent has a route of
> its own ([A2A agents](docs/a2a-agents.md)): the gateway serves the reviewed
> card, passes calls with the agent's own credential and keeps each person's
> tasks theirs; tools that speak only MCP ask agents through the endpoint,
> and long calls survive. **Agents:** an agent is a service account with keys
> of its own, which work only while the person who made them may still run
> the agent, and are revoked when that person leaves; people and groups are
> given Run, Call and Manage on it, its spend is its own, and a person who
> holds Run can work as it for an hour with `sekisho run --as`. An agent
> starts read-only: of an environment's MCP servers it reaches the tools
> they say are read-only, and anything more waits for the owner of the
> entry. A key can also be limited to some of its environment's models,
> servers and tools. All of it is tested end to end against mock MCP
> servers and agents, **not yet against a real third-party server** such as
> GitHub ([the check to run by hand](docs/mcp.md#trying-it-with-a-real-server-github)).
> [Each model call](docs/budgets-and-spend.md#what-is-kept-of-each-call) is
> recorded with what it cost, [each MCP tool call and agent
> call](docs/audit.md#mcp-and-agent-calls) with how it went, [sign-ins and
> connected accounts](docs/audit.md#sign-ins-sessions-and-accounts), [each
> change an admin makes](docs/audit.md#changes) with what was there before
> and after, and refused requests with why, though [not every
> refusal](docs/audit.md#what-isnt-recorded). An admin or an
> auditor reads the records through the API and [exports
> them](docs/audit.md#reading-and-exporting) as CSV or NDJSON; anyone else reads
> their own. A program such as a SIEM's collector pulls them with an [audit
> key](docs/audit.md#audit-keys). An admin can add and test signed
> [webhooks](docs/alerts.md); the alerts they are for come next, and then the web UI.
> Everything below describes what release 1 will do; the
> [documentation](docs/README.md) describes what works today.

## What release 1 will do

- **Environments.** Each team gets one bundle:
  - who may use it, and an owner;
  - its models and its default model, MCP servers (each with a tool
    allow-list) and A2A agents;
  - its skills, plugins and prompts;
  - its instructions, short texts every coding session loads, such as
    "run `make check`, not `cargo test`";
  - toolkits, reusable sets of catalog entries shared by several
    environments, such as a FinOps toolkit of MCP servers, A2A agents,
    skills, plugins, prompts and instructions; an environment delivers
    each entry once;
  - its budgets;
  - labels, such as a cost centre, which travel with its spend exports.

  Environments are edited in the web UI or through the API, exported and
  imported as YAML, or kept in Git, where UI edits become pull requests
  (GitHub first).
- **Models and providers.** Anthropic, OpenAI, Gemini, Amazon Bedrock, Azure
  and any OpenAI-compatible endpoint, including open-weight models rented
  from hosts such as Scaleway, Together or Fireworks (picked from a list of
  known hosts) or served on your own machines. An environment can mix models
  from several providers, so Claude Code can use Claude and an open-weight
  model side by side. A model whose host refuses the gateway's request
  for streamed usage, such as Mistral on Microsoft Foundry, can be set to
  leave it out. Provider keys are encrypted at rest and
  never reach developers. A request for a model the environment doesn't allow
  is refused before it reaches a provider.
- **Keys.** People sign in and use short-lived tokens, which the CLI fetches
  when a coding tool needs one, so no long-lived secret is written to a
  developer's machine. CI and automation use environment keys (`sek_…`),
  best an agent's, that can carry their own budget and can be suspended,
  resumed or revoked. An agent's key ends within 90 days, and a person's
  within a year unless an admin sets another limit. A key whose owner or maker
  has had no access for 7 days is revoked for good, and every list shows the
  day a key was last used. Revoking a key ends running sessions within
  seconds. After a leak, an admin can revoke every key of an environment, or
  of the whole install, at once. Any key can be narrower than its
  environment, limited to some of its models, MCP servers and tools.
- **Agents as service accounts.** An agent has an identity of its own, with
  its own keys, environments, spend and budget. Admins create agents, and
  only admins change what an agent reaches. Users and groups are given Run,
  Call or Manage access to an agent, each separately: Run uses its identity
  and keys, Call sends it work, and Manage edits it and gives out Run and
  Manage. Only admins give Call, since a called agent works with its own
  access, which may reach further than the caller's.
  Run never reaches further than the person's own access, and every agent
  key expires within 90 days. A new agent reaches only tools marked
  read-only; other tools are granted one at a time, and a tool that isn't
  marked read-only also needs its catalog entry owner's approval.
- **Fail-closed.** Unknown, expired and revoked keys are always refused. If
  the gateway can't reach Sekisho's checks, requests are refused too, unless an
  admin chooses to let that check fail open. Remote MCP servers and A2A
  agents stay unreachable even then.
- **Budgets** per person (in one environment or across all), per
  environment and per key, over a day, week or month. When a budget runs
  out, the next request is refused with a message naming the budget and when
  it resets. A budget can cover only some models, so capping the large
  ones leaves the cheaper ones usable; its alerts warn before the limit
  and say which models are left. Sekisho never switches a request to
  another model itself.
  - Requests already running finish, so spend can pass a limit a little.
    An admin can make a budget a hard cap instead: each request's most it
    could cost is held before it is let through, so spend stays within
    the limit, at the price of refusing the last requests that might have
    fit.
  - Spend is priced at the admin's prices for each model (input, output,
    cache reads and cache writes), or else from the gateway's model catalog.
    Admin prices follow the catalog's higher rates for long prompts and
    for fast service tiers, unless the admin sets a model's own.
  - A stream that ends before the provider reports its usage (Esc, a dropped
    connection, a revoked key) is charged an estimate: its prompt plus the
    answer that reached the client. So is any answer from a host that
    reports no usage. Each request is charged once.
  - Budgets and spend are shown in your currency: an admin picks the
    display currency and sets its exchange rate. Underneath, Sekisho records
    spend in US dollars, the currency providers price in.
  - A cache report shows what each person, environment, key and model
    spends on prompt-cache reads and writes. It also estimates
    cache rebuilds: requests that wrote the whole context to the cache
    again after a break longer than the cache lasts, and what they cost
    beyond a cache read.
  - Spend, cache use and refusals by coding tool: Sekisho records which of
    the eight tools made each model call, and its version, from a header
    `sekisho use` sets, since some tools copy another's User-Agent. Admins
    can compare what each tool costs a team on the same models, and see
    which tool versions are still in use.
  - Budgets send alerts to signed webhooks, at 50%, 80% and 100% by default.
  - Spend exports as CSV, JSON or [FOCUS](https://focus.finops.org/), the
    FinOps cost format, so it can sit beside the rest of the company's cloud
    spend.
- **MCP and A2A.** One governed MCP endpoint per environment, combining its
  remote MCP servers, with tool allow-lists.
  - MCP clients such as Claude Code sign in to Sekisho themselves.
  - Sekisho signs each user in to remote servers that need OAuth (GitHub,
    Slack, Linear and so on), keeps their tokens, and sends each request with
    its own user's token. Admins can cap the scopes those tokens get, per
    server and per environment. An environment key uses its owner's
    connected accounts only if the owner allowed it when making the key.
  - A tool's sign-in works only on that environment's MCP endpoint. People
    approve each tool on a page that shows where its sign-in goes, then
    choose which accounts to connect.
  - It works over SSH without forwarding a port, and in CI with an
    environment key. Tools start `sekisho mcp`, a local bridge that uses
    the CLI's sign-in or the key, so neither is written to a file.
  - It works with clients on the 2026-07-28 MCP specification and on earlier
    ones. Sekisho removes URL-mode elicitation, so no server can start a
    sign-in that goes around Sekisho.
  - A remote MCP server's own instructions, text it sends for the model,
    are dropped unless an admin keeps them for that catalog entry, so a
    server can't slip text into every session. Kept text is at most 4,096
    characters in all, what Claude Code keeps.
  - Local (stdio) MCP servers run on the developer's machine.
  - A2A agents go behind the same gateway, with the same checks. Every
    coding tool reaches them as tools on the environment's MCP endpoint, so
    tools without an A2A client can use them too. Each agent's card is
    pinned when its catalog syncs, and clients get that reviewed copy from
    Sekisho, never a description that changed unseen. Agents linked to a
    Sekisho agent always get a signed token naming the caller; others get
    one only when their catalog entry turns it on.
    Push notifications are refused, and task IDs belong to the person who
    started them, so no one else can read or cancel a task.
- **Catalogs from Git.** MCP servers, A2A agents, skills, plugins, prompts,
  instructions and toolkits, pinned to commits. The MCP and skill catalogs use
  Obot-compatible formats; plugins use Claude Code's plugin and
  marketplace format, which is also
  what Microsoft APM's `apm pack` produces, so teams that write their agents
  and skills with APM can publish them through Sekisho, checked against the
  file hashes in APM's lock file.
  - Every catalog entry has an owner.
  - Admins publish entries one at a time, each version numbered, and
    everyone signed in can browse what is published and read its files.
    Publishing only decides what people see; environments get what an
    admin applied.
  - Toolkits are catalog entries too, kept in Git, so a change to one waits
    for an admin to apply it like any other. A toolkit holds entries only,
    never models; access and budgets stay with environments.
  - Every local MCP server names an exact package version or image digest,
    so a new release can't reach developers until an admin applies it. An
    entry without one is refused.
  - An admin can quarantine an entry. It leaves every environment at once and
    its owner is alerted. `sekisho status` warns developers who still have it
    installed, and their next `sekisho use` removes it.
  - `sekisho check` runs the same checks on a catalog repository, or on
    environments kept in Git, so a CI job refuses what Sekisho would.
- **Delivery.** `sekisho use <environment>` installs an environment into Claude
  Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Pi, Qwen Code or Kilo
  CLI, for one project or globally:
  - model and MCP endpoints, the environment's default model, local MCP
    servers, skills, plugins and prompts;
  - instructions, each as a file of Sekisho's own that the tool loads at
    every session start, such as `.claude/rules/` for Claude Code and
    `developer_instructions` for Codex. Sekisho never writes the
    repository's own `AGENTS.md` or `CLAUDE.md`, and an instruction with
    hidden Unicode characters is refused;
  - several environments in one folder, which add up: each tool takes its
    models from one of them and gets every environment's MCP servers, skills,
    plugins and prompts; two environments that deliver different content
    under the same name are refused, and nothing is renamed; skills and
    local MCP servers have names unique across the whole install, so they
    never clash;
  - a lock file, with checks for hidden Unicode characters and for paths that
    escape the target folder;
  - a diff of what changed;
  - beside a global install of another environment, a list of what the global
    one adds to the project and which one each tool uses for a shared name.

  The CLI fetches everything from Sekisho, so it works where developer
  machines can reach only Sekisho and internal mirrors.

  `sekisho status` also lists MCP servers and plugin marketplaces that Sekisho
  didn't install. That report stays on the developer's machine.
- **Sign-in** with local accounts, GitHub, GitLab, Google, Microsoft Entra,
  LDAP and Active Directory, or any OIDC provider. Several can be on at once.
  There is no SAML: Dex can't refresh a SAML sign-in, so identity providers
  connect through OIDC, which they all offer. An identity provider's groups
  are named after its connector, such as `github/acme:platform`, so they
  never mix with Sekisho's own groups or another provider's; environments'
  access groups, `SEKISHO_ADMIN_GROUPS` and `SEKISHO_AUDITOR_GROUPS` name them
  that way. Offboarding a
  person ends their sessions, revokes their keys and hands what they own to a
  new owner, in one step.
- **Audit** of model calls, MCP tool calls, calls to agents, access decisions
  and admin changes, with filters and NDJSON or CSV export. Auditors read all of
  it and change nothing, and a SIEM pulls it with a key of its own that opens
  nothing else. It also records
  account events: approving an MCP client, connecting or disconnecting an
  account, and making a key that can use connected accounts. Tokens, prompts
  and responses are not recorded.
- **No licence keys, user caps or phone-home.** Kubernetes is optional.

## Using it

A developer signs in once, installs their team's environment and starts their
coding tool:

```bash
sekisho login https://sekisho.example.com
sekisho use data-team
claude
```

| Command | What it does |
|---|---|
| `sekisho login [url]` | Sign in through a browser, or with `--device` on a machine without one |
| `sekisho env list` | List the environments you can use |
| `sekisho use <env>` | Install an environment (`--target` picks the coding tool, `--global` installs for your user) |
| `sekisho status` | Show what's installed and whether it's current, your spend, and config Sekisho didn't install |
| `sekisho uninstall <env>` | Remove an environment |
| `sekisho token` | Print a fresh token; coding tools call it as a credential helper |
| `sekisho run <tool>` | Start a coding tool that can't fetch a fresh token itself (Gemini CLI, Qwen Code, OpenCode, Kilo CLI, Pi, Copilot CLI), through a local proxy that keeps its token fresh |
| `sekisho mcp <env>` | Connect a coding tool to the environment's MCP endpoint over SSH or in CI; coding tools start it themselves |
| `sekisho connections` | List, connect and disconnect your accounts on remote MCP servers |
| `sekisho keys …` | Manage environment keys |
| `sekisho check [path]` | Check a catalog repository, or environments kept in Git, as Sekisho would (for CI) |
| `sekisho logout` | Sign out |

CI and containers set `SEKISHO_URL` and `SEKISHO_KEY` (an environment key,
best an agent's) instead of signing in. The CLI runs on macOS, Linux and
Windows, and keeps its tokens in the operating system's keyring, never in a
file; no coding tool's config file ever holds a token.

### Signing in without the CLI

Without the CLI, a token comes from the device flow (RFC 8628), which
needs only `curl` and a browser. First ask for a code:

```bash
curl -s -d client_id=sekisho-cli https://sekisho.example.com/oauth/device_authorization
```

Open `verification_uri_complete` from the answer, check that the code
matches, press *Continue* and sign in. Then fetch the tokens with the
answer's `device_code`:

```bash
curl -s -d client_id=sekisho-cli -d grant_type=urn:ietf:params:oauth:grant-type:device_code -d device_code=DEVICE_CODE https://sekisho.example.com/oauth/token
```

The access token works for an hour, or until the session ends if that is
sooner, as a bearer token, on the gateway's environment routes
(`/env/<environment>/...`) and on Sekisho's API. The refresh token gets a
new one until the session ends,
[7 days after sign-in](docs/people-and-sign-in.md#how-long-a-session-lasts)
by default:

```bash
curl -s -d client_id=sekisho-cli -d grant_type=refresh_token -d refresh_token=REFRESH_TOKEN https://sekisho.example.com/oauth/token
```

Each refresh asks the identity provider again, through Dex, for local
accounts and for GitHub, GitLab, Google, Microsoft, LDAP and OIDC sign-ins.
Dex v2.46.1 reports a provider's refusal as a failure of its own, which
Sekisho treats as Dex being unavailable rather than ending sessions, so
remove someone who leaves by offboarding them in Sekisho.
[People and sign-in](docs/people-and-sign-in.md) has the rest: tokens, the
first admin, local accounts, identity providers and offboarding.

## How it works

```mermaid
flowchart LR
    subgraph dev["Developer machine or CI"]
        CLI["sekisho CLI"]
        AG["Coding agents"]
    end
    AGW["agentgateway<br/>(patched fork)"]
    SK["Sekisho server<br/>API, UI, hooks"]
    GA["Sekisho gateway agent"]
    DEX["Dex"]
    PG[("PostgreSQL")]
    UP["Model providers,<br/>MCP servers, A2A agents"]

    CLI --> SK
    AG -- "models, MCP, A2A" --> AGW
    AGW -- "checks: keys, access, budgets" --> SK
    AGW -. "traces (optional)" .-> SK
    SK --> GA --> AGW
    AGW --> UP
    SK --> DEX
    SK --- PG
```

- **[agentgateway](https://github.com/agentgateway/agentgateway)** carries all
  traffic. Sekisho configures it, and answers its external authorisation,
  rate-limit and response-processing calls for every request. Sekisho runs a
  [patched fork](https://github.com/arindamchoudhury/agentgateway/tree/sekisho/v1.8.1):
  agentgateway v1.8.1 with six fixes.
- **The Sekisho server** (Rust) holds environments, keys, budgets and catalogs
  in PostgreSQL. It is the OAuth 2.1 server for its CLI, UI and MCP clients.
  It writes the audit records itself, as it answers agentgateway's calls and
  as changes are made; agentgateway's OpenTelemetry traces are an optional
  extra. It can run as several replicas.
- **The gateway agent** runs next to each agentgateway. It receives
  configuration from the Sekisho server and writes agentgateway's config file,
  which agentgateway reloads live without ending running streams.
- **[Dex](https://github.com/dexidp/dex)** connects local accounts and external
  identity providers. Sekisho manages it, so admins never edit Dex's files.
- **The web UI** is React and TypeScript, served by the Sekisho server.

Each environment gets its own routes on the gateway:

| Route | For |
|---|---|
| `/env/<name>/anthropic` | Anthropic Messages API, for Claude Code and others |
| `/env/<name>/openai` | OpenAI-compatible API, for Codex, OpenCode and others |
| `/env/<name>/gemini` | Gemini API, for Gemini CLI and others |
| `/env/<name>/mcp` | The environment's MCP servers, combined |
| `/env/<name>/a2a/<agent>` | Each A2A agent |

A model route takes only a POST to a model endpoint, for a model the
environment lists, through a client API that reaches it; anything else is
refused before any provider is called, with Sekisho's JSON (or, for a
query the routes don't take, agentgateway's 403). [The
gateway](docs/gateway.md) lists the endpoints, which API reaches which
model, and every refusal.

## Running it

- **To try it:** one Docker Compose file starts Sekisho, the gateway agent with
  agentgateway, Dex and PostgreSQL, with a local admin account.
- **In production:** a Helm chart runs Sekisho and Dex with two or more
  replicas each, the gateway agent with agentgateway, and an external
  PostgreSQL.
- **Releases** will publish a server image and CLI binaries for macOS, Linux
  and Windows, with checksums. Each release names the agentgateway version it
  was tested with.

## Coming from Obot

Release 1 aims to let an Obot admin move a real team in an afternoon.

- Paste your Obot catalog repository URLs and Sekisho adds them as sources.
  MCP server and skill catalogs work as they are. Obot virtual MCP servers can
  become one environment each, and any differences are listed.
- Teams on Obot's local accounts can keep local accounts; no identity provider
  is needed.
- Sekisho reads the catalogs you point it at. It doesn't ship Obot's public
  catalog.
- Not yet: importing Obot's profiles, budgets and access policies, and running
  MCP servers centrally. Both are planned for release 2.

## Later releases

Plans for after release 1, which can change:

| Release | Adds |
|---|---|
| 2 | Hosted MCP servers, with egress rules; importing Obot profiles, budgets and access policies; rate limits on requests and tokens; model routing and fallbacks; more coding tools, Antigravity and Kiro first; enforced settings for each coding tool, including sandbox and approval modes, the settings that switch hooks off, and what a tool sends around the gateway; an MCP Registry API endpoint, and the official MCP Registry as a catalog source; MCP's Enterprise-Managed Authorization (ID-JAG); Kubernetes pods and CI jobs signing in with their own identity tokens; SCIM; email invites and password resets; catalog entry lifecycle, access requests, scanners and signature checks; a webhook for risk signals from other security tools |
| 3 | Human approval of tool calls on a signed-in Sekisho page that shows the exact arguments, including on a phone; guardrails, starting with one-way redaction on the model route of personal data and secrets the provider would see, and checks of MCP tool results for hidden or agent-addressed text; audit pushed to a SIEM; detecting changed MCP tool definitions; rules that depend on earlier actions in a session; adoption analytics, with usage per catalog entry; tamper-evident audit; a compliance mapping, with a dated inventory export |
| 4 | A device agent: an inventory of each machine's AI tools, and per-action rules |

## Licence

Apache-2.0. See [LICENSE](LICENSE).

## Background

Sekisho builds on ideas from several projects:

- [ackstorm/ach](https://github.com/ackstorm/ach) (Agent Capability Hub):
  governed environments, environment keys, dollar budgets and delivery to
  coding tools;
- [Obot](https://github.com/obot-platform/obot): the overall shape of the
  platform and its catalog formats;
- [Microsoft APM](https://github.com/microsoft/apm): lock files and content
  checks;
- the [Agentic Identity Broker](https://github.com/zalando-incubator/agentic-identity-broker):
  delegated access to SaaS MCP servers;
- [Cupcake](https://github.com/eqtylab/cupcake): rules on each tool call.
