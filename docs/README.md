# Sekisho documentation

These pages describe what Sekisho does **today**, while release 1 is being
built. The [README](../README.md) describes the whole of release 1, much of
which doesn't exist yet, such as the web UI.
Remote MCP servers are called through each environment's
[MCP endpoint](mcp.md), and A2A agents at their own [routes](a2a-agents.md). What these pages
describe is built and tested, most of it end to end against agentgateway
v1.8.1 and Dex v2.46.1. The eight coding tools of release 1 are tested
end to end too, each installed by `sekisho use` and calling the gateway,
at the versions the [CLI page](cli.md#the-tools-tested-end-to-end) lists,
and each signing in to an environment's MCP endpoint with its own flow
(what each does with an environment's servers and agents is under
[MCP](mcp.md#with-an-environments-servers-and-agents));
other versions aren't proven, nor are Windows and macOS (the tools run
on Linux in the tests). The tools were driven by their sign-in commands
and by runs with a prompt, with a script standing in for the browser;
Copilot CLI and Qwen Code, which sign in only in a session, were driven
that far and no further. A person's real browser, a tool's interactive
use and a real model weren't tried. Catalogs are proven
end to end against a Git server, a container registry and agent cards in
the mock, not against GitHub, GitLab, Docker Hub, GHCR or real agents; Git
mode's pull requests are proven against a mock of GitHub's API, not GitHub
itself.
MCP and A2A are proven against mocks, not real services. The remote MCP
servers in the tests are a mock that speaks MCP and plays an OAuth
authorization server, and the agents are a mock that speaks A2A v1.0 and
v0.3. **No test connected a real third-party MCP server (GitHub, Linear,
Slack, Atlassian) or called a real A2A agent**, so how such a server signs
people in, which scopes it names and grants, whether it can revoke a token
and when its tokens end are known only from what they publish. Sekisho's
side of those is proven against the mock: the scope caps, a server that
grants too much, a token that stops working, and the person's own token
reaching the server and nothing else. [MCP](mcp.md#trying-it-with-a-real-server-github)
has a check to run by hand with GitHub's. Also not tried: a person's real
browser at the consent and connect pages; MCP 2026-07-28 and MCP tasks with
any of the eight tools (none of them speaks 2026-07-28; the tasks were
tried with a test client, and by hand with Claude Code's terminal app); and
1,000 environments with servers and agents in each (300 were, and 3,000
with models only); Sekisho is designed for 100.
[Agents](agents.md) and [narrower keys](environments-and-keys.md#narrower-keys)
are proven end to end against the gateway: who may Run and Call an agent, an
agent's key following its creator through a group and offboarding, an agent
starting read-only and growing by an owner's approval, a key limited to some
models, servers and tools, acting as an agent with `--as`, and tokens signed
with ES384 (a forged one refused). So is reading and exporting the audit: an
admin and a person reading that person's key, calls and refusal, a pull that
goes on where it was, and `sekisho audit export` in both formats; an auditor
exporting another person's calls; and an audit key reading them, refused by the
gateway on the model, MCP and A2A routes, and refused on the audit's once it is
revoked. So are [webhooks](alerts.md), against a receiver in the mock: a signed
test message that arrives once with two Sekishos running, and one that is tried
again after a failure. Not proven end to end: what a real provider does with
[a request that names another model](gateway.md#a-request-that-names-another-model),
and whether Claude Code tries again without it; a provider *negotiating* the hybrid post-quantum key exchange (a
test sees the gateway offer it first, but the mock doesn't speak it and no real provider was
tried); MCP tasks on a server limited to some tools (proven by a render
test only); an EdDSA token from before the upgrade verifying through the
gateway (proven inside Sekisho only, since a fresh stack has no EdDSA key),
and an upgrade with old and new replicas running together (not supported and
unsafe: an old replica that is left running can't read the new ES384 key, so
its auth cache stops reloading and it keeps honouring revoked keys, offboarded
people and ended sessions as of its last good load; stop every old replica
before `sekisho migrate`, [Running Sekisho](running.md)); a delegated
token being exchanged again a few minutes before its hour ends (no test waits
that hour); [a session's
limit](people-and-sign-in.md#how-long-a-session-lasts) beyond the CLI's own
session on a model route: a running stream cut by it, a coding tool's session,
a token exchanged for an MCP endpoint or an agent, a limit that an admin set,
and the end that an upgrade gives to open sessions (each proven inside Sekisho
only); the `audit` lines in the server's log, which are checked inside
Sekisho's tests, never read back through a running stack; the [records of
changes](audit.md#changes), read from a running stack's database only for a
person's key that they made and an admin revoked, and a quarantine and its
lifting; the [records of
refusals](audit.md), read from a running stack's database only
for a revoked key and another environment's key on the model route and a
scope beyond its cap (the
rest inside Sekisho's tests); most filters of [reading and
exporting](audit.md#reading-and-exporting) the records, an export that is
cut, an auditor by a group, and an audit key that expires or is replaced (each
proven inside Sekisho only); a [log
level](running.md#logs) set by an admin, the [deletion of old
records](audit.md#how-long-records-are-kept) and the [legal
hold](audit.md#legal-hold) (each proven inside Sekisho only); the [limit on how
long people's keys last](environments-and-keys.md#how-long-a-key-lasts), set by
an admin or by the upgrade (proven inside Sekisho only); the day a key was last
used and the [revocation of keys without
access](environments-and-keys.md#keys-without-access) (each proven inside
Sekisho only);
a [webhook's later attempts](alerts.md#attempts), its 410, its new secret and
its refused addresses (proven inside Sekisho only), a webhook over `https://`,
and any real chat tool; and
exchanging a Kubernetes service account's token for an agent's, which doesn't
exist yet.
The end-to-end tests send every request through agentgateway to a mock
provider that speaks each API (Anthropic Messages, Chat Completions,
Responses, Gemini, Bedrock Converse and Azure's paths), and check what
reached it and what was charged. **None of them calls a real provider
yet**, so nothing is proven against the real services: not Anthropic,
OpenAI or Gemini, not Bedrock (its AWS signing and cloud identity are
checked only as the mock receives them), not Azure (a key, an Entra
service principal, the cloud identity or Claude on Foundry), and not the
open-weight hosts or the host presets. Where a page says how a provider
answers, it comes from agentgateway's source and the providers' own
documentation.

| Page | What it covers |
|---|---|
| [Running Sekisho](running.md) | The `sekisho` binary's commands, its settings, and what it needs from PostgreSQL, Dex and agentgateway |
| [Audit records](audit.md) | What Sekisho records when it refuses a request, when someone signs in and when something is changed, what a record holds, what is kept of model, MCP and agent calls, who can read it, audit keys for programs, exporting it and fetching it into a SIEM, how long all of it is kept, and the legal hold |
| [Alerts](alerts.md) | Webhook endpoints: adding and testing them, the formats for programs, chats and Teams, attempts, the delivery log, verifying a signature, and a new secret |
| [The API](api.md) | Who may call what, JSON conventions, error answers, and every route |
| [Providers and models](providers-and-models.md) | Model providers, their credentials, OpenAI-compatible hosts and presets, models and their prices |
| [Environments and keys](environments-and-keys.md) | Environments, who may use them, their catalog entries and toolkits, default models, labels, YAML, what machines read to install one, and environment keys |
| [Agents](agents.md) | Agents as service accounts: who may Run, Call and Manage them, their keys and budgets, and what an admin alone does |
| [Budgets and spend](budgets-and-spend.md) | Dollar budgets, and how each request is charged |
| [The gateway](gateway.md) | Calling models through an environment's routes, which client API reaches which model, and every refusal |
| [MCP](mcp.md) | How MCP clients register and sign in, `sekisho mcp` over SSH and in CI, redirect addresses and the MCP settings |
| [A2A agents](a2a-agents.md) | Calling A2A agents through an environment: routes and served cards, what may be asked, whose tasks are whose, agent credentials and the caller token |
| [Catalogs](catalogs.md) | Catalog sources (MCP servers, A2A agents, skills, plugins, prompts, instructions and toolkits), syncs, entries, owners, quarantine, registry credentials and importing Obot catalogs |
| [The `sekisho` CLI](cli.md) | Installing it, the tool versions tested end to end, signing in with `sekisho login`, where tokens are kept on each system, `sekisho token` and `logout`, `env list`, `keys` and `agents`, installing an environment with `sekisho use` and `uninstall` (what each of the eight coding tools gets), starting a tool with `sekisho run`, `sekisho mcp`, `sekisho status`, `sekisho check`, exporting the audit, `SEKISHO_URL` and `SEKISHO_KEY`, exit codes |
| [People and sign-in](people-and-sign-in.md) | Signing in, tokens, a token for one MCP endpoint, the first admin, local accounts, identity providers, groups, admins, auditors and offboarding |
| [Testing on Linux](testing-on-linux.md) | `make check`: building Sekisho and running every test, the images and the end-to-end suite on a Linux machine |
| [Testing on Linux by hand](testing-on-linux-by-hand.md) | The same checks as commands to run one at a time, with a results checklist |
| [Testing on WSL 2](testing-on-wsl.md) | Running the Linux checks on Windows, in a WSL 2 distribution with Docker Desktop |

Sekisho runs [agentgateway](https://github.com/agentgateway/agentgateway),
[with six fixes of its own](https://github.com/arindamchoudhury/agentgateway/tree/sekisho/v1.8.1), in front of the model providers, and
answers its checks. People
sign in through [Dex](https://github.com/dexidp/dex), which Sekisho manages.
