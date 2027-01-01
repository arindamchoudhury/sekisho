# Running Sekisho

There is no packaged install yet: the Docker Compose file for trying
Sekisho and the Helm chart come later in release 1. Today Sekisho runs from
its `Dockerfile`, and `e2e/docker-compose.yml`, which the end-to-end tests
use, is a complete working example. It is built for the tests (with a test
route and a mock model), so copy its shape, not its secrets or its
`SEKISHO_TRUSTED_PROXIES`, which trusts every private address.

## What it needs

| Part | Version | Notes |
|---|---|---|
| PostgreSQL | 18 | Sekisho's only state. Run `sekisho migrate` before `serve`, and after each upgrade. A data directory made by PostgreSQL 19 can't be opened by 18, and PostgreSQL has no downgrade: nothing was released on 19, so only someone who kept a 19 volume is affected. Remove it (Compose: `docker compose down -v`), or dump it with 19's `pg_dump` and restore the dump into 18. **Stop every old replica before `sekisho migrate`; this release can't be upgraded by a rolling update** (on Kubernetes, use `strategy: Recreate` or scale to zero first). Until each gateway has loaded the new version's configuration, its model calls are refused with 400 [`unreadable_fields`](gateway.md#when-the-gateway-says-no). From `migrate` on, an old replica can't sign anybody in or refresh a session. The upgrade also gives every open session [an end, 7 days after its sign-in](people-and-sign-in.md#how-long-a-session-lasts), whatever limit is set later: people and coding tools whose sign-in is older than that sign in again, and each such session gets one [`session.ended`](audit.md#sign-ins-sessions-and-accounts) record. Connected accounts aren't affected, and no environment key stops at once, but a person's key that had no end, or one more than 365 days away, [ends 365 days after `migrate`](environments-and-keys.md#how-long-a-key-lasts). From this version on, making a person's key without an end is refused unless an admin lifts that limit, so scripts must send `expires_at` (`--expires`). A key that is already `invalid` at the upgrade is [revoked for good](environments-and-keys.md#keys-without-access) 7 days after the first check, which comes an hour after `serve` starts. `migrate` also reads every audit record once, so it takes longer the more there are. This version also starts to delete old records: audit records, calls and daily totals that are [old enough](audit.md#how-long-records-are-kept), the first an hour after `serve` starts. To keep them, raise the setting or turn on the [legal hold](audit.md#legal-hold) before that. The first new `serve` makes an ES384 signing key, which an older replica can't read. An old replica that is still running can't sign tokens with it, its JWKS fails and it can't check tokens signed with it, and worse, every reload of its auth cache fails from then on (the log says `auth cache reload failed; keeping the previous data`), so it keeps serving what it knew at its last good load and never loads anything again until it is stopped. On it, a key revoked or suspended, a person offboarded or disabled and a session ended after that moment stay in effect as they were; it ignores what this release adds (a key's creator, a key's narrower limits, the agents' read-only default and their grants), and it doesn't know a key made after that moment at all. An old replica restarted after the key exists can't start. Going back to an older release once an ES384 key exists is not supported: the older version can't read the key and there is no down migration |
| [Dex](https://github.com/dexidp/dex) | v2.46.1 | Run it with `DEX_API_CONNECTORS_CRUD=true`, or Sekisho can't manage identity providers. Its gRPC API must be on, and `enablePasswordDB: true` for local accounts. Use PostgreSQL storage: with Dex's in-memory storage, a local account's refresh hangs. Sekisho registers its own client with Dex (`sekisho`), so Dex's config needs none. Leave the limits on its refresh tokens unset: [Sekisho ends sessions itself](people-and-sign-in.md#how-long-a-session-lasts) |
| [agentgateway](https://github.com/agentgateway/agentgateway) | v1.8.1 with six fixes | Use `ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-4`, built from [this branch](https://github.com/arindamchoudhury/agentgateway/tree/sekisho/v1.8.1); it isn't an official agentgateway release. Its fixes: it doesn't miss a config written while it loads one, an MCP server gets its own address in `Host`, a call to an MCP server that crosses a config change never mixes the old config with the new one, every TLS connection to a provider, MCP server or agent offers the hybrid post-quantum key exchange (X25519MLKEM768) first, JSON nested through a key its parser keeps for itself no longer ends the process (RUSTSEC-2026-0650), and a model request with that key [is refused](gateway.md#when-the-gateway-says-no). Run it with `-f <config file>`, `SESSION_KEY` and `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE=true` set, beside a gateway agent that writes the file. Start it after the agent's first write: agentgateway reads the file's `config` section (how long it keeps DNS answers, among others) only when it starts. MCP sessions need `SESSION_KEY`, the same on every gateway. It also listens on port 3001 of its own loopback address, so nothing else beside it may use that port or be let onto that loopback |
| `git` | 2.37 or later | On the server, which runs it to read catalog sources; the image has it. 2.37 brought `http.curloptResolve`, which Sekisho uses to pin each Git host to the addresses it checked: an older `git` ignores it, so with one every sync fails, saying so |

`AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE=true` keeps agentgateway on Bedrock's
Converse API. Without it, agentgateway v1.8 calls Bedrock's native
endpoints, which need other IAM permissions, and Sekisho's checks of which
client API reaches which model no longer match what the gateway does.

Sekisho reaches some places itself, so the server needs outbound HTTPS to
them: the Git hosts of catalog sources, the container registries of their
images (to resolve each image tag to its digest), A2A agents (to fetch
and pin their cards), and the hosts of [webhooks](alerts.md). It reaches MCP
servers too ([Checking MCP servers](#checking-mcp-servers)). Before each
connection it resolves the host and checks every address
([below](#private-and-refused-addresses)). It then connects to the checked
addresses only, and follows no redirects. It uses no HTTP proxy, so a closed
network needs a direct route to these hosts. It verifies certificates against
the system's certificate store (the image's `ca-certificates`).

### Private and refused addresses

Sekisho checks the addresses of a provider's `base_url` when the provider is
saved, and those of the outside hosts above, and of GitHub's API in [Git
mode](environments-and-keys.md#git-mode), at each connection it makes. If a
host has several addresses, all of them must pass.

| Address | Rule |
|---|---|
| Private and local: `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `100.64.0.0/10`, `127.0.0.0/8`, `192.0.0.0/24`, `198.18.0.0/15`, `240.0.0.0/4`, `::1`, `fc00::/7`, `fec0::/10`, `64:ff9b:1::/48` | Only with `allow_private_network` on the provider, the catalog source or the webhook, or in Git mode's settings |
| Cloud metadata: `169.254.169.254`, `100.100.100.200`, `168.63.129.16`, `fd00:ec2::254`, `fd00:ec2::23`, `fd20:ce::254`, `fd00:c1::a9fe:a9fe`, `fd00:a9fe:a9fe::1`, `fd00:42::42` | Never |
| Link-local, unspecified, reserved, multicast and Teredo: `169.254.0.0/16`, `0.0.0.0/8`, `224.0.0.0/4`, `255.255.255.255`, `::`, `fe80::/10`, `ff00::/8`, `2001::/32` | Never |
| Any other | Allowed |

"Never" holds with `allow_private_network` too, and for the addresses that
are inside a private range.

An IPv6 address that carries an IPv4 one is judged by the IPv4 one: NAT64
(`64:ff9b::/96`), 6to4 (`2002::/16`), and the forms `::ffff:10.0.0.1` and
`::10.0.0.1`. So on an IPv6-only network a public host works as usual, and a
private one needs `allow_private_network`. An address in `64:ff9b:1::/48`, a
network's own NAT64, is private whatever it carries. It is never allowed if a
cloud metadata or link-local IPv4 address is at any place where NAT64 may put
one (RFC 6052, for a prefix of 48, 56, 64 or 96 bits). With a 48- or 56-bit
prefix that also refuses a few private hosts whose own address has `169.254`
in it, such as `10.169.254.5`.

Two things go by other rules:

- A client's [metadata document](mcp.md#a-client-id-metadata-document) must be
  at a public address: `allow_private_network` doesn't apply to it.
- agentgateway makes the model calls, the calls to MCP servers' tools and the
  calls to an agent's own route. Sekisho doesn't check the addresses those
  calls connect to: keep the gateway away from cloud metadata addresses with a
  rule in your network.

**Before you upgrade**, look for hosts that an earlier version took for
public: those in `192.0.0.0/24`, `198.18.0.0/15`, `240.0.0.0/4`, `fec0::/10`
and `64:ff9b:1::/48`, and those at a private IPv4 address inside an IPv6 one.
A public name counts too if your network's DNS answers it with such an
address, as Istio's DNS proxy (`240.240.0.0/16`) and some VPN clients do. Look
too for remote MCP servers at an address in the table's first three rows if
their entry [settles the
sign-in](mcp.md#how-sekisho-knows-a-server-signs-people-in), such as with
`sign_in: none`: an earlier version didn't check those. Turn
`allow_private_network` on for the private ones **before** the upgrade: the
earlier version has the setting, and nothing stops. A host in a "Never" row must
move, and so must such an MCP server at one of Sekisho's own addresses.

If you turn it on only afterwards:

- A provider that is already saved keeps working. It is checked the next time
  you change it, even if you change only its key.
- A repository there can't be synced, and an entry whose registry or agent
  card is there is refused at the next sync. Environments keep what they have.
  The first sync after the change puts it right; you can [start
  one](catalogs.md#syncs).
- An MCP server leaves its environments' tools at its next [daily
  check](mcp.md#how-sekisho-knows-a-server-signs-people-in). If its entry
  settles the sign-in, that is usually within about 30 seconds of the upgrade.
  It comes back within about half an hour of your turning the setting on. One
  kind stays: a server whose entry leaves the sign-in to Sekisho, and that
  Sekisho took for open until it refused a person's call. But until you turn it
  on nobody can sign in to it with OAuth, and if its authorization server is at
  such an address too, a connected account stops working when its access token
  ends.
- `sekisho_ask_<agent>` tools fail until you turn it on.

### Agents' tool grants after the upgrade

An approval used to be tied to a tool's name, description, input schema and
annotations. It is now tied to the [whole
definition](agents.md#what-an-agent-may-call), such as its title and output
schema too.

- **A tool that is unchanged keeps its grants.** You do nothing. The first check
  of its server that succeeds after the upgrade moves them to the new digest,
  each with one [`tool_grant.carried_over`](audit.md#changes) record. That is
  usually within about 10 minutes; for a server that is quarantined or that no
  environment lists, it is when it is checked again.
- **A tool the server doesn't list at that check** needs a new approval when it
  returns, even if it is the same: Sekisho can't tell.
- **A change before that check can't be seen** if it is only in a field the
  earlier version didn't look at, such as the title: that version stored nothing
  of it. If that matters for a tool, read its definition at the server, and
  `sekisho grants refuse` the grant if it isn't what you want. After that check,
  every change makes the grant stale.
- `sekisho grants pending` now also lists approvals that went stale, those from
  before the upgrade too.
- `sekisho grants approve` now asks before it approves: a script must name the
  definition with `--digest`.
- The `definition_sha256` in the records of agents' calls changes once for every
  tool.

## Commands

The `sekisho` binary (the image's entry point) has these commands:

| Command | What it does |
|---|---|
| `sekisho serve` | Runs the API, sign-in, agentgateway's hooks, and publishes agentgateway's configuration. It can run as several replicas on one database |
| `sekisho migrate` | Applies database migrations (needs `SEKISHO_DATABASE_URL`) |
| `sekisho gateway-agent --server <url> --config-path <file>` | Runs beside agentgateway, fetches its configuration from Sekisho and writes the file agentgateway reads (needs `SEKISHO_GATEWAY_TOKEN`) |
| `sekisho admin-link --email <email>` | Prints a one-time link that makes a local admin, for an operator who has lost every admin (needs `SEKISHO_DATABASE_URL` and `SEKISHO_PUBLIC_URL`) |
| `sekisho login`, `sekisho token`, `sekisho logout` | For developers: sign in to a Sekisho server, print a fresh token, sign out. See [The `sekisho` CLI](cli.md) |
| `sekisho mcp <env>` | For coding tools over SSH and in CI: a local MCP server that forwards to the environment's MCP endpoint. See [MCP](mcp.md#over-ssh-and-in-ci-sekisho-mcp) |

`sekisho serve` stops on SIGTERM (what Docker and Kubernetes send; on Unix
only) or Ctrl-C, and logs `shutting down` at
[`info`](#logs):

1. The API and the `extAuthz` hook stop taking connections and finish the
   requests already running. Gateway agents' waiting polls answer at
   once; each agent asks again, reaching another replica or the restarted
   server. An [export of the audit](audit.md#exports) that is running is cut.
2. Answers still streaming through agentgateway get
   `SEKISHO_SHUTDOWN_GRACE` (default `20s`) to finish. They pass through
   Sekisho's stream guard, so the gRPC hooks keep serving meanwhile, and
   a stream that finishes still reports its usage.
3. Streams still running after the grace are ended, as a
   [revoked key](gateway.md#while-a-request-runs) ends one, and new ones
   are refused with 503: the tool keeps what it already got. Each is
   charged an [estimate](budgets-and-spend.md#how-a-request-is-charged).
4. Sekisho waits up to 7 seconds for spend still being recorded, the
   reports it [kept for another replica](budgets-and-spend.md#with-several-replicas)
   included, then
   writes the audit records still queued, for at most 10 seconds and
   never past the time below, and exits. A database that is away doesn't
   hold the stop: the records not written are logged.

So a stop takes at most the grace plus about 9 seconds, one of them to tell
the other replicas that this one is gone and to save which keys were used: 29
seconds by default, inside
Kubernetes' default 30-second termination grace. If your tools' answers often
run longer, raise `SEKISHO_SHUTDOWN_GRACE`, and the termination grace
(`terminationGracePeriodSeconds`, or Compose's `stop_grace_period`) to at
least 10 seconds more; whatever the orchestrator kills first is cut without
its estimate.

## Settings

`sekisho serve` reads `SEKISHO_*` environment variables. An empty value
counts as unset, and a bad value stops it at start, naming the variable
but never quoting a secret.

| Variable | Required | Meaning |
|---|---|---|
| `SEKISHO_DATABASE_URL` | yes | PostgreSQL, such as `postgres://sekisho:...@db/sekisho` |
| `SEKISHO_DATABASE_MAX_CONNECTIONS` | no | The connection pool's size, 1 to 1000; default 20. Each replica opens about four more: two to listen for changes, one to reload its copy of the keys and one to publish the gateway's config. PostgreSQL's own `max_connections` needs room for all of them; without it, `serve` may not start, and a running replica that loses one of them hears of changes late, such as a revoked key, until there is room. At most a quarter of it (at least one) records spend at any time, so many requests ending on one budget don't keep new ones waiting |
| `SEKISHO_ENCRYPTION_KEY` | yes | Standard base64 of 32 random bytes (`openssl rand -base64 32`). It encrypts provider credentials, signing keys, and the URLs and secrets of [webhooks](alerts.md) in the database: keep it safe, and keep it the same |
| `SEKISHO_PUBLIC_URL` | yes | Where people and programs reach Sekisho, such as `https://sekisho.example.com` |
| `SEKISHO_GATEWAY_URL` | no | Where coding tools reach agentgateway, such as `https://ai.example.com`: each environment's delivery document gives tools `<this>/env/<name>` as their model routes' base. Default: `SEKISHO_PUBLIC_URL`, for an ingress that sends `/env/` and `/.well-known/oauth-protected-resource/env/` to agentgateway and the rest to Sekisho. A path in this URL comes before `env/` in both |
| `SEKISHO_BOOTSTRAP_TOKEN` | yes | At least 16 characters; makes the first admin on `/setup`, and nothing once there is one |
| `SEKISHO_GATEWAY_TOKEN` | yes | At least 16 characters, different from the bootstrap token; gateway agents use it to fetch agentgateway's configuration |
| `SEKISHO_DEX_ISSUER` | yes | Dex's issuer, as browsers reach it, such as `https://sekisho.example.com/dex` |
| `SEKISHO_DEX_URL` | no | Where Sekisho reaches Dex over HTTP, if not at the issuer's origin |
| `SEKISHO_DEX_GRPC` | yes | Dex's gRPC API, `host:port` |
| `SEKISHO_ADMIN_GROUPS` | no | Comma-separated groups whose members are admins: Sekisho groups, or identity providers' groups as `<connector>/<group>` |
| `SEKISHO_AUDITOR_GROUPS` | no | The same for [auditors](people-and-sign-in.md#admins-and-auditors), who read and export all audit records and change nothing |
| `SEKISHO_HOOKS_HTTP_TARGET` | yes | Where agentgateway reaches Sekisho's HTTP hook, `host:port`, such as `sekisho:9080` |
| `SEKISHO_HOOKS_GRPC_TARGET` | yes | Where agentgateway reaches Sekisho's gRPC hooks, such as `sekisho:9081` |
| `SEKISHO_SERVICES_TARGET` | yes | Where agentgateway reaches the services listener, as `host:port`, such as `sekisho:9082` |
| `SEKISHO_HOOKS_FAIL_OPEN` | no | Comma-separated hooks agentgateway lets requests past when Sekisho can't be reached: `authz`, `ratelimit`, `extproc`. Unset, every hook fails closed, which is safest: an open `authz` lets anyone through while Sekisho is down. MCP and A2A requests always fail closed |
| `SEKISHO_LISTEN` | no | The API and sign-in listener; default `0.0.0.0:8080` |
| `SEKISHO_HOOKS_HTTP_LISTEN` | no | The HTTP hook (agentgateway's `extAuthz`); default `0.0.0.0:9080` |
| `SEKISHO_HOOKS_GRPC_LISTEN` | no | The gRPC hooks (spend recording and the stream guard); default `0.0.0.0:9081` |
| `SEKISHO_SERVICES_LISTEN` | no | The services listener: the gateway's token exchange and Sekisho's own MCP server; default `0.0.0.0:9082`. Only agentgateway may reach it |
| `SEKISHO_TRUSTED_PROXIES` | no | IP addresses and ranges, comma-separated, such as `10.0.5.10,10.0.6.0/28`: proxies and load balancers in front of Sekisho. List only their own addresses, never a range that also holds clients: a client at a listed address can choose the address Sekisho reads. List a proxy only if it adds the address that connected to it to the end of `X-Forwarded-For`, or replaces the header with it. One that passes the header on unchanged, as a TCP load balancer does, lets every client choose. A request from one of them is taken to come from the client its `X-Forwarded-For` names, read from the right, past listed addresses. An entry that isn't an address ends the reading: it and everything to its left are ignored, and the last address read counts (the proxy's own, if none was read). From anyone else the header is ignored. [Sign-in requests](people-and-sign-in.md#limits-on-sign-in-requests) and [registration](mcp.md#dynamic-registration) are limited by this address, so list your proxy, or everyone shares its allowance. It applies to [requests through the gateway](gateway.md#which-coding-tool-made-a-call) too: there the address Sekisho starts from is the one connected to agentgateway, so list the proxies in front of the gateway as well. There, a line that isn't UTF-8 makes Sekisho ignore the whole header. Default: none |
| `SEKISHO_LOG` | no | How much Sekisho [logs](#logs): `error`, `warn`, `info` or `debug`; default `info`. Also read by `migrate`, `admin-link` and `gateway-agent`. A level that an admin set wins over it on every `serve` |
| `SEKISHO_SHUTDOWN_GRACE` | no | How long answers still streaming get to finish when Sekisho stops ([Commands](#commands)): a whole number and a unit, such as `45s` or `2m`; from `0s` to `1h`; default `20s` |
| `SEKISHO_CATALOG_SYNC_INTERVAL` | no | How long after a catalog source's sync the next is due: a whole number and a unit, `s`, `m`, `h` or `d`, such as `30m`; from `1m` to `7d`; default `1h`. Sekisho looks for due sources every 30 seconds, and syncs one at a time |

`SEKISHO_E2E_PLAIN_HTTP=1` lets catalog sources, registries, agents and
webhooks be reached over plain HTTP, and the [package registries](catalogs.md#package-registries)
be `http://` URLs. `SEKISHO_E2E_ACCESS_TOKEN_SECONDS` (10 to 3600) makes
access tokens last that long instead of an hour.
`SEKISHO_E2E_TOOL_PROBE_SECONDS` (5 to 3600) makes the
[probes of MCP servers' tools](agents.md#what-an-agent-may-call) run that
often instead of every 10 minutes. `SEKISHO_E2E_RATELIMIT_TARGET`
(`host:port`) sends agentgateway's rate-limit calls to another replica than
the stream guard's. All four are for the end-to-end tests alone: only a
build with the `e2e` feature accepts them, and any other build refuses to
start with one set.

Expose only the API listener to people. The hook listeners are for
agentgateway alone.

Sekisho talks to Dex in plain HTTP and gRPC for now, so keep both on a
private network: Dex's gRPC API manages passwords and connectors, and must
never be published. Browsers reach Dex only at `SEKISHO_DEX_ISSUER`.

At start, `serve` registers itself with Dex in the background. Until that
succeeds, signing in answers 503, and it keeps trying.

## When the database doesn't answer

Every replica keeps a copy of the keys, people and access it checks requests
against, and hears of changes from PostgreSQL. When that goes wrong it
recovers by itself:

- **The connection it hears of changes on** may drop without being closed,
  when a NAT or a load balancer forgets idle connections or the database's
  host disappears. That is noticed within about 10 seconds. The replica then
  connects again and reloads everything, so a change made meanwhile, such as
  a revoked key, is applied then.
- **A reload that fails or takes too long** is given up and tried again about a
  second later. The limit starts at 5 seconds and grows while the database is
  slow, to at most 5 minutes, so a large install still gets through. After a
  slow time, a connection that dies in the middle of a reload is therefore
  noticed later. Publishing the gateway's config works the same way.

Both have connections of their own, so they don't wait behind requests.

**While a replica can't reach the database at all**, it keeps its last copy,
however old, and logs `the auth cache keeps its previous data` at each try:

| Traffic | What happens |
|---|---|
| New model requests | Refused, since budgets can't be read: usually agentgateway's own 403 after 2 seconds, sometimes Sekisho's 503. With `authz` in [`SEKISHO_HOOKS_FAIL_OPEN`](#settings) they go through without a budget check |
| Calls to MCP servers nobody signs in to | Go on, checked against the copy. A tool that is just starting may fail to connect (a server with `keep_instructions`) or wait about 30 seconds for its list of tools |
| Calls to MCP servers people [sign in to](mcp.md#connecting-your-accounts) | Fail |
| Agent (A2A) calls that continue a task or conversation, or go to an agent that is told who calls | Refused |
| Other agent calls | May still reach the agent, which does the work, but the answer is cut off once it names a task or conversation |
| Model and MCP streams already running | Go on, checked against the copy. Their spend may be lost, which is logged as an error |

So a key revoked through a replica that still reaches the database can keep
working on one that doesn't, for the calls and streams that go on.

Connect Sekisho to PostgreSQL directly, without a pooler such as PgBouncer.
Sekisho sets limits as it connects, which PgBouncer refuses by default, and
a pooler in transaction mode brings no change notifications.

## The services listener

agentgateway reaches a third private listener, `SEKISHO_SERVICES_LISTEN`:

- `POST /oauth/exchange` (RFC 8693) gives the gateway a person's token for
  one MCP server, and only for that server's current URL, so a gateway on an
  old configuration gets nothing;
- `/mcp/<environment>` is Sekisho's own MCP server. It has no tools yet.

**Its port must be reachable only from agentgateway.** Like the hooks, don't
publish it. The two secrets that protect it are made on first start, kept
sealed in the database and shared by every replica. They can't be rotated
yet.

## Checking MCP servers

Every 30 seconds `serve` checks the remote MCP servers that are due: their host
and address and, unless the entry settles it, [whether they sign people
in](mcp.md#how-sekisho-knows-a-server-signs-people-in). It also asks servers to
revoke the tokens of connections that were removed. So Sekisho needs outbound
HTTPS to the servers in your catalogs and to their authorization servers.

## Logs

Sekisho logs to standard output, at one of four levels. Each adds to the one
before:

| Level | What it adds |
|---|---|
| `error` | What failed, such as a charge or a record the database didn't take |
| `warn` | What an operator should look at, such as a request nothing could price |
| `info` (the default) | What Sekisho did: what admins changed, each [refusal](audit.md#what-is-recorded), and each request Sekisho estimated, with who paid (person and key), the model, the token counts and the amount |
| `debug` | Details of single requests, such as the coding tool and the client's address |

`SEKISHO_LOG` sets the level. An admin can change it while Sekisho runs, for
instance to look into a problem:

```bash
curl -s -X PUT -H "Authorization: Bearer $TOKEN" \
  -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/log-level \
  -d '{"log_level": "debug"}'
```

Every replica of `serve` takes it within 10 seconds, and keeps it after a
restart. `{"log_level": null}` goes back to `SEKISHO_LOG`. It doesn't reach
the gateway agent, which goes by its own `SEKISHO_LOG`. No level changes what
the [audit](audit.md) records.

Logs name people by user ID and never contain secrets: provider credentials,
tokens, passwords, setup links and connector settings are left out. `debug` is
for Sekisho's own lines: the libraries it uses stay at `info`, since theirs can
hold prompts and answers. No level logs a token, a prompt, a tool's arguments
or an answer.

## The gateway agent

Run one gateway agent beside each agentgateway, sharing a volume for the
config file:

```bash
sekisho gateway-agent --server http://sekisho:8080/ --config-path /config/config.yaml
```

It waits on `GET /internal/gateway/config` for each new version, which
Sekisho publishes as soon as an admin's change is saved, and writes the
file; agentgateway reloads it without ending running requests. A change is
usually live at the gateway within a second.

With several replicas, each builds the config after a change. One that read
the database before another replica saved its config doesn't save its own, which
may lack the newest change: it reads again and builds a new one.

The config holds the providers' keys and the credentials of A2A agents, so the
database keeps it encrypted, and only the newest version. There is no going back
to an older one: to undo a change, change it back.

The agent writes each version once. When a new version lands while
agentgateway is still loading the one before, the build Sekisho runs loads
it as soon as that load ends. The released agentgateway never loads such a
version
([agentgateway/agentgateway#4427](https://github.com/agentgateway/agentgateway/issues/4427)),
so beside it a gateway can keep an older config after a burst of changes,
until the next change: run the build named above.

Measured with the end-to-end stack in Docker Desktop, with five models per
environment. Each environment's model entries and MCP routes make the config
about 3.8 KB larger, and agentgateway's reload takes longer as it grows. The
design target is a change live within 5 s, for an install of 100
environments; the larger sizes here show where it stops holding:

| Environments | Config | One change live after | Last of a burst of that many | Added median latency |
|---|---|---|---|---|
| 300 | 1.7 MB | about 1 s | 1.1–3.0 s | under 0.5 ms |
| 1,500 | 5.8 MB | 4.4 s | 3.1 s | 0.6 ms |
| 3,000 | 11.7 MB | **4.9–7.2 s**, median 5.2 s | **8.1 s** | 3.2 ms |

So past about 1,500 environments, a change can take longer than the target.

Servers and agents make each environment's share of the config larger. With
five servers that sign people in and an agent in every environment it was
about 14 KB, and at 300 environments (4.4 MB) one change was live after
2.0–2.9 s and the last of a burst of 300 after 2.8 s. On a stack the other
end-to-end suites had already used (5.6 MB of config) the same changes took
2.2–3.6 s. So the target is passed at far fewer environments than in the
table; how many wasn't measured.

On the same stack, 1,000 idle MCP streams spread over those environments
took about a third of one CPU core in agentgateway and a quarter in Sekisho,
and about 450 MiB more memory in agentgateway. agentgateway sends a
keep-alive on each every second, which goes through Sekisho's stream hook.
The hooks still added about 2.5 ms to a model call, a new environment was
still live within 3 s, and no stream ended when the config reloaded.
Quarantining a server, and connecting or disconnecting an account, don't wait
for the config: Sekisho's check applies them. On Windows
with Docker Desktop, share the file through a Docker volume, not a folder
from Windows: changes to a Windows folder don't reach agentgateway, so it
never reloads.

The agent speaks plain HTTP to Sekisho only, so run it on the same private
network as Sekisho; `--server` refuses an `https://` URL for now.
