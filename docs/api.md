# The API

Sekisho's API is served under `/api/v1` on its admin listener
(`SEKISHO_LISTEN`, port 8080 by default). There is no web UI or CLI for it
yet, so these pages show it with `curl`.

## Who may call it

A call needs a session token, `Authorization: Bearer <token>`, which
you get by [signing in](people-and-sign-in.md#signing-in). Two kinds of key work
on a few routes, sent the same way, and never elsewhere on the API:

- Environment keys (`sek_…`) work on the gateway and on the four routes machines
  read (an environment's delivery document and its files, spend, and reference
  checks).
- [Audit keys](audit.md#audit-keys) (`sekaudit_…`) work on the three routes
  `GET /api/v1/audit/…`, and not on the gateway.

Who may call what:

- `/api/v1/me…` is for anyone signed in.
- `GET /api/v1/audit/…` is for anyone signed in, who gets [what they may
  read](audit.md#who-reads-what): an admin or an
  [auditor](people-and-sign-in.md#admins-and-auditors) everything, anyone else
  their own. It is also for active audit keys, which read everything.
- The four routes machines read are for anyone signed in and for active
  environment keys; a key reads only its own environment. A key that is
  revoked, expired or suspended, or whose owner may no longer use its
  environment, gets 401 with the reason.
- `/api/v1/agents…` (except what is marked for admins in
  [Agents](agents.md#the-routes)) is for anyone signed in who holds a level
  on the agent, or is an admin; anyone else gets the answer for an agent
  that doesn't exist.
- Everything else is for admins: people marked as an admin, and members of
  the groups in `SEKISHO_ADMIN_GROUPS`. Anyone else gets 403, an auditor too.

A token made for one MCP endpoint, by a coding tool's
[sign-in](mcp.md#signing-in) or by
[exchanging](people-and-sign-in.md#a-token-for-one-mcp-endpoint) the CLI's,
works only on that endpoint: the API answers it with 401. So does a
[token for working as an agent](people-and-sign-in.md#a-token-for-an-agent)
(the exchange with `agent` and `environment`): it is for the gateway's model
and MCP routes alone.

The person, or the key, is read from the database on every call, so
disabling someone, removing their admin or auditor mark or revoking a key
applies to the next call.

```bash
TOKEN=...   # an access token from /oauth/token
curl -s -H "Authorization: Bearer $TOKEN" https://sekisho.example.com/api/v1/me
```

## Conventions

- Request and answer bodies are JSON, with `snake_case` fields. A request
  with a field the route doesn't know is refused (400; 422 for an
  environment, listed with its other problems), so a misspelt field never
  goes unnoticed. Environments may also be sent and read as YAML.
- The records of the audit are the exception to `snake_case`: they have
  [OpenTelemetry's names](audit.md#fields), such as `gen_ai.request.model`, or
  start with `sekisho.`.
- Lists are answered whole, except two. The audit's come in pages: ask with
  the `next_cursor` of one as the `cursor` of the next. A webhook's
  [deliveries](alerts.md#the-delivery-log) take a `limit` and a `before`.
- Money is a decimal string of US dollars with at most six decimal places,
  such as `"3"` or `"0.075"`: no sign, exponent, separator or currency
  symbol.
- Model prices are dollars per 1,000,000 tokens.
- Times are RFC 3339 in UTC, such as `"2026-12-01T00:00:00Z"`.
- IDs are UUIDs, except those of environment keys and audit keys (12
  characters).
- Secrets you send (provider credentials, connector settings, catalog
  sources' tokens, registry passwords, webhooks' URLs) are never answered back,
  and never written to the log. The signing secret of a
  [webhook](alerts.md) is answered once, when it is made.

## Errors

Every error is JSON with an `error` code and a `message` for people:

```json
{"error": "validation", "message": "some fields are invalid",
 "fields": [{"field": "base_url", "message": "an OpenAI-compatible provider needs a base URL"}]}
```

| Status | `error` | When |
|---|---|---|
| 400 | `bad_request` | The body isn't JSON, misses a required field, or has one the route doesn't know; on the audit's routes, a parameter that is unknown, given twice, empty or of the wrong type |
| 400 | `invalid_cursor` | A `cursor` of the audit that isn't one, or is another query's: start again without it |
| 401 | `unauthorized` | No session token (or, where a key may call, no active key), or one that isn't valid; also an environment key or an audit key on a route it isn't for; the answer has `WWW-Authenticate: Bearer realm="sekisho"` |
| 403 | `forbidden` | Not an admin, on an admin route; or neither an admin nor an auditor, asking for someone else's audit records |
| 404 | `not_found` | No such thing, or a name that can't be one |
| 409 | `conflict` | It already exists, or it can't change that way (the message says why) |
| 409 | `in_use` | It can't be deleted while something uses it; the message names what |
| 422 | `validation` | Some fields are invalid; `fields` lists each with a message, all at once |
| 503 | `unavailable` | Something Sekisho needs, such as Dex, can't be reached, or records from before an export's `to` are still being written; try again |
| 500 | `internal` | A fault in Sekisho; the details are in the server's log |

## Routes

| Method and path | What it does | Page |
|---|---|---|
| `GET /api/v1/me` | Who you are: your ID, email, name, groups and whether you're an admin or an auditor | [People](people-and-sign-in.md#you) |
| `GET`, `POST /api/v1/me/connections` | Your connections to MCP servers; get a one-time link to make one | [Connecting](mcp.md#connecting-your-accounts) |
| `DELETE /api/v1/me/connections/{id}` | Remove one: `{"revoked"}` | [Connecting](mcp.md#connecting-your-accounts) |
| `GET /api/v1/me/agents` | The agents you hold a level on, with your levels | [Agents](agents.md#the-routes) |
| `GET /api/v1/me/environments` | The environments you may use | [Environments](environments-and-keys.md#the-environments-you-may-use) |
| `GET`, `POST /api/v1/me/keys` | Your environment keys; make one, with `limits` to narrow it | [Keys](environments-and-keys.md#environment-keys), [Narrower keys](environments-and-keys.md#narrower-keys) |
| `POST /api/v1/me/keys/{id}/{suspend,resume,revoke}` | Change one of your keys | [Keys](environments-and-keys.md#environment-keys) |
| `GET /api/v1/me/environments/{name}/connections` | Each server of an environment you may use that signs people in, with your connection or `null` | [Connecting](mcp.md#connecting-your-accounts) |
| `GET /api/v1/me/environments/{name}/delivery` | Everything `sekisho use` installs for an environment you may use, or your key's environment | [What `sekisho use` reads](environments-and-keys.md#what-sekisho-use-reads) |
| `GET /api/v1/me/environments/{name}/blobs/{sha256}` | One file the environment delivers, by its SHA-256 | [Files](environments-and-keys.md#files) |
| `GET /api/v1/me/spend` | The budgets that count you, or your key, with this window's spend | [Your spend](budgets-and-spend.md#your-spend) |
| `POST /api/v1/check/references` | Whether catalog references each name one entry, for CI | [Checking references](catalogs.md#checking-references) |
| `GET`, `POST /api/v1/providers` | List or add model providers | [Providers](providers-and-models.md#providers) |
| `PATCH`, `DELETE /api/v1/providers/{name}` | Change or delete a provider | [Providers](providers-and-models.md#changing-a-provider) |
| `GET /api/v1/provider-presets` | The known OpenAI-compatible hosts | [Presets](providers-and-models.md#host-presets) |
| `GET`, `POST /api/v1/models` | List or add models | [Models](providers-and-models.md#models) |
| `DELETE /api/v1/models/{name}` | Delete a model | [Models](providers-and-models.md#models) |
| `GET /api/v1/environments` | List environments | [Environments](environments-and-keys.md#environments) |
| `GET`, `PUT`, `DELETE /api/v1/environments/{name}` | Read, create or replace, or delete one; as JSON, or as YAML with `Content-Type` or `Accept: application/yaml` | [Environments](environments-and-keys.md#environments), [YAML](environments-and-keys.md#yaml) |
| `PATCH /api/v1/environments/{name}` | Change its owner: `{"owner"}` only | [Owners](environments-and-keys.md#owners) |
| `POST /api/v1/environments/{name}/proposals` | Propose an environment's new version, or its deletion, as a GitHub pull request (Git mode) | [Git mode](environments-and-keys.md#git-mode) |
| `GET`, `PUT`, `DELETE /api/v1/git-mode` | Read, turn on or change, or turn off Git mode | [Git mode](environments-and-keys.md#git-mode) |
| `GET /api/v1/environments/{name}/keys` | Every key for an environment | [Keys](environments-and-keys.md#keys-for-admins) |
| `POST /api/v1/keys/{id}/{suspend,resume,revoke}` | Change anyone's key | [Keys](environments-and-keys.md#keys-for-admins) |
| `GET`, `POST /api/v1/agents` | Admins: list agents; make one | [Agents](agents.md#the-routes) |
| `GET`, `PATCH /api/v1/agents/{name}` | Read an agent (any level); change its description and A2A link (Manage) | [Agents](agents.md#the-routes) |
| `POST /api/v1/agents/{name}/{disable,enable}` | Admins: disable or enable an agent | [Agents](agents.md#the-routes) |
| `PUT`, `DELETE /api/v1/agents/{name}/access/{level}` | Give or take Run, Manage (Manage) or Call (admins) | [Agents](agents.md#the-routes) |
| `GET`, `POST /api/v1/agents/{name}/keys` | An agent's keys; make one (Run) | [Agents](agents.md#keys) |
| `POST /api/v1/agents/{name}/keys/{id}/{suspend,resume,revoke,rotate}` | Change or rotate one of its keys (Run) | [Agents](agents.md#keys) |
| `POST /api/v1/agents/{name}/budgets`, `DELETE …/budgets/{id}` | Budget an agent; delete its budget (Manage) | [Agents](agents.md#budgets) |
| `GET`, `POST /api/v1/agents/{name}/grants` | The tools an agent has been asked for and granted beyond its read-only default; ask for some (Manage) | [What an agent may call](agents.md#what-an-agent-may-call) |
| `DELETE /api/v1/agents/{name}/grants/{kind}/{source}/{entry}/{tool}` | Take a grant away (Manage, the entry's owner, or an admin) | [What an agent may call](agents.md#what-an-agent-may-call) |
| `GET /api/v1/grants/pending` | The requests waiting for you, and the grants that went stale and can be approved again, on entries you own (all, for an admin), each with the `digest` of the definition an approval would be for | [What an agent may call](agents.md#what-an-agent-may-call) |
| `POST /api/v1/grants/{agent}/{kind}/{source}/{entry}/{tool}/{approve,refuse}` | Decide a request (the entry's owner, or an admin); an approval may name the `digest` it read, and is 409 if the tool has changed since | [What an agent may call](agents.md#what-an-agent-may-call) |
| `GET`, `POST /api/v1/budgets` | List or add budgets | [Budgets](budgets-and-spend.md) |
| `DELETE /api/v1/budgets/{id}` | Delete a budget | [Budgets](budgets-and-spend.md) |
| `GET /api/v1/budgets/{id}/status` | Spend in the current window | [Budgets](budgets-and-spend.md#how-much-is-left) |
| `GET /api/v1/users`, `GET`, `PATCH /api/v1/users/{id}` | People; mark admins and auditors, disable or enable | [People](people-and-sign-in.md#people) |
| `POST /api/v1/users/{id}/offboard` | Offboard someone in one step | [Offboarding](people-and-sign-in.md#offboarding) |
| `GET`, `POST /api/v1/groups`, `DELETE /api/v1/groups/{name}` | Sekisho's groups | [Groups](people-and-sign-in.md#groups) |
| `PUT`, `DELETE /api/v1/groups/{name}/members/{user}` | Add or remove a member | [Groups](people-and-sign-in.md#groups) |
| `POST /api/v1/local-accounts`, `DELETE /api/v1/local-accounts/{id}` | Make or delete a local account | [Local accounts](people-and-sign-in.md#local-accounts) |
| `POST /api/v1/local-accounts/{id}/reset` | Reset a local account's password | [Local accounts](people-and-sign-in.md#local-accounts) |
| `GET /api/v1/connectors`, `PUT`, `DELETE /api/v1/connectors/{id}` | Identity providers' connectors | [Identity providers](people-and-sign-in.md#identity-providers) |
| `POST /api/v1/signing-keys/rotate` | Rotate the key that signs session tokens | [Tokens](people-and-sign-in.md#tokens) |
| `GET`, `POST /api/v1/catalog-sources` | List or add catalog sources; adding starts a sync | [Sources](catalogs.md#sources) |
| `GET`, `PATCH`, `DELETE /api/v1/catalog-sources/{name}` | Read, change or delete a source (409 `in_use` while an environment, or another source's toolkit, lists its entries) | [Sources](catalogs.md#sources) |
| `POST /api/v1/catalog-sources/{name}/sync` | Sync a source now (202) | [Syncs](catalogs.md#syncs) |
| `GET /api/v1/catalog-sources/{name}/syncs/latest` | What the latest sync found and refused | [Syncs](catalogs.md#syncs) |
| `POST /api/v1/catalog-sources/{name}/apply` | Apply the latest sync | [Apply](catalogs.md#apply) |
| `POST /api/v1/catalog-sources/import-obot` | Add Obot catalog repositories as sources | [Importing Obot catalogs](catalogs.md#importing-obot-catalogs) |
| `GET /api/v1/catalog-sources/{name}/vmcps` | Obot virtual servers offered as environments | [Virtual servers](catalogs.md#virtual-servers) |
| `POST /api/v1/catalog-sources/{name}/vmcps/{key}/environment` | Create an environment from one (never replacing one) | [Virtual servers](catalogs.md#virtual-servers) |
| `GET /api/v1/catalog/{kind}` | The catalog entries of a kind (`mcp-servers`, `a2a-agents`, `skills`, `plugins`, `prompts`, `instructions`, `toolkits`), each with the `toolkits` that list it | [Entries](catalogs.md#entries) |
| `GET`, `PATCH /api/v1/catalog/{kind}/{source}/{name}` | An entry with its revisions (a toolkit's with their `members`); change its owner | [Entries](catalogs.md#entries), [Toolkits](catalogs.md#toolkits), [Owners](catalogs.md#owners) |
| `GET /api/v1/catalog/{kind}/{source}/{name}/files/{path}` | A file of an entry's applied revision | [Entries](catalogs.md#entries) |
| `POST`, `DELETE /api/v1/catalog/{kind}/{source}/{name}/quarantine` | Quarantine an entry, or lift that | [Quarantine](catalogs.md#quarantine) |
| `PUT`, `DELETE /api/v1/catalog/a2a-agents/{source}/{name}/credential` | The one header Sekisho sends an A2A agent on every call (the value is never answered) | [Agent credentials](a2a-agents.md#agent-credentials) |
| `PUT`, `DELETE /api/v1/catalog/mcp-servers/{source}/{name}/oauth-client` | The OAuth client Sekisho uses at a server | [Clients](mcp.md#the-oauth-client-sekisho-uses) |
| `GET /api/v1/registry-credentials`, `PUT`, `DELETE /api/v1/registry-credentials/{host}` | Container registries' credentials | [Registry credentials](catalogs.md#registry-credentials) |
| `GET`, `PUT /api/v1/key-settings` | How long people's keys last | [How long a key lasts](environments-and-keys.md#how-long-a-key-lasts) |
| `GET`, `PUT /api/v1/sign-in-settings` | How long sessions last | [How long a session lasts](people-and-sign-in.md#how-long-a-session-lasts) |
| `GET`, `PUT /api/v1/log-level` | How much `serve` logs | [Logs](running.md#logs) |
| `GET /api/v1/audit/events` | What was refused, who signed in and what was changed, in pages or as a file | [Reading and exporting](audit.md#reading-and-exporting) |
| `GET /api/v1/audit/calls` | The same for model, MCP and agent calls | [Reading and exporting](audit.md#reading-and-exporting) |
| `GET /api/v1/audit/calls/{request_id}` | The calls and events of one request | [Reading and exporting](audit.md#reading-and-exporting) |
| `GET`, `POST /api/v1/audit-keys` | The keys programs read the audit with; make one | [Audit keys](audit.md#audit-keys) |
| `POST /api/v1/audit-keys/{id}/revoke` | Revoke one | [Audit keys](audit.md#audit-keys) |
| `GET`, `PUT /api/v1/audit-retention` | How long audit records, calls and daily totals are kept | [How long records are kept](audit.md#how-long-records-are-kept) |
| `GET`, `PUT /api/v1/legal-hold` | The hold that stops the deletion of old records | [Legal hold](audit.md#legal-hold) |
| `GET`, `POST /api/v1/webhooks` | The endpoints Sekisho sends signed messages to; add one, which answers its secret once | [Alerts](alerts.md#adding-an-endpoint) |
| `GET`, `PATCH`, `DELETE /api/v1/webhooks/{id}` | Read, change, turn off or on, or delete one | [Alerts](alerts.md#the-routes) |
| `POST /api/v1/webhooks/{id}/rotate-secret` | Give it a new secret, answered once | [A new secret](alerts.md#a-new-secret) |
| `POST /api/v1/webhooks/{id}/test` | Send it a test message (202; 409 while it is off) | [Alerts](alerts.md#the-routes) |
| `GET /api/v1/webhooks/{id}/deliveries` | What was sent to it, newest first, with each attempt | [The delivery log](alerts.md#the-delivery-log) |
| `POST /api/v1/webhooks/{id}/deliveries/{delivery}/redeliver` | Send a message again (202; 409 while it is off) | [The delivery log](alerts.md#the-delivery-log) |
| `GET`, `PUT /api/v1/mcp-settings` | How MCP clients may register | [MCP settings](mcp.md#settings) |
| `GET`, `PUT /api/v1/package-registries` | The npm and Python registries machines' local MCP servers use | [Package registries](catalogs.md#package-registries) |

Gateway agents use one more route, `GET /internal/gateway/config`, with
the gateway token ([Running Sekisho](running.md#the-gateway-agent)).
