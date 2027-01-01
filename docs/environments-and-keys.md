# Environments and keys

An **environment** is what a team's coding tools use: a list of models,
the groups whose members may use it, and its own routes on the gateway
(`/env/<name>/…`, see [The gateway](gateway.md)). An **environment key**
lets a program use one environment without signing in, such as a CI job.

## Environments

Only admins manage environments. `PUT /api/v1/environments/{name}` creates
the environment or replaces it whole:

```bash
curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/environments/data-team \
  -d '{
    "description": "The data team",
    "access_groups": ["data", "github/acme:data-eng"],
    "models": ["claude-sonnet-4-5", "gpt-5", "mistral-small-3.2"],
    "default_models": {"openai": "gpt-5"},
    "small_model": "mistral-small-3.2",
    "labels": {"cost-centre": "4711", "team": "data"},
    "mcp_servers": ["github", {"server": "docs@platform", "tools": ["search", "read"]}],
    "a2a_agents": ["cost-analyst"],
    "skills": ["pdf"],
    "plugins": [],
    "prompts": ["monthly-review"],
    "instructions": ["data-style", "review-rules@platform"],
    "toolkits": ["finops"]
  }'
```

| Field | Meaning |
|---|---|
| `api_version` | Optional in JSON; `sekisho/v1alpha1` if given |
| `kind` | Optional in JSON; `Environment` if given |
| `name` | Optional in JSON; must match the name in the path. 1–63 lowercase letters, digits or hyphens, starting and ending with a letter or digit, but not `models`, which the gateway would misread in a Gemini path. It is also the route prefix |
| `description`, `notice` | Text for people. The notice is meant to be shown to whoever uses the environment |
| `access_groups` | Who may use it: Sekisho groups by name, or identity providers' groups as `<connector>/<group>`, such as `github/acme:platform`. No groups means no one may use it |
| `models` | The [models](providers-and-models.md#models) its routes serve, in order, from any providers. Each must exist, and none twice |
| `default_models` | The model each coding tool starts on, per API format: `anthropic`, `openai`, `gemini` ([below](#default-models)) |
| `small_model` | A model for tools that call one in the background, as Claude Code does; one of `models` |
| `labels` | Key–value pairs kept with the record of each model call ([below](#labels)) |
| `mcp_servers` | [Catalog](catalogs.md) MCP servers: a name, or `{"server", "tools", "scopes"}` to allow only those tools and ask only for those [OAuth scopes](#oauth-scopes) |
| `a2a_agents`, `skills`, `plugins`, `prompts` | Catalog entries of each kind |
| `instructions` | [Instructions](catalogs.md#instructions) every session loads, in this order; with its toolkits', at most 16 KiB ([below](#what-an-environment-delivers)) |
| `toolkits` | [Toolkits](catalogs.md#toolkits), whose entries the environment delivers too |
| `owner` | JSON only: the owner's user ID. Without it, the owner stays the same, or the admin who creates the environment owns it. `PATCH` changes it on its own ([below](#owners)) |

In [Git mode](#git-mode), environments change through pull requests instead.

Every list keeps its order. A field the environment doesn't know is
refused, and so is every problem at once (422, `fields` naming each, such
as `skills[1]` or `default_models.openai`).

The answer adds `id`, `owner_email`, `created_at`, `updated_at`,
`effective_default_models`, `catalog_status` and `delivered`. A fetched
environment can be sent back as it is: those fields are ignored.
`GET /api/v1/environments` lists every environment, and
`GET /api/v1/environments/{name}` reads one.

A change usually reaches the gateway within a second, and within a few
seconds after a burst of changes ([Running Sekisho](running.md#the-gateway-agent)),
without ending requests already running.

If other changes to the same environment keep getting in first, a `PUT` is
409 `conflict` and nothing is saved: send it again.

`DELETE /api/v1/environments/{name}` deletes the environment with its
keys, its budgets, its keys' budgets and its [webhooks](alerts.md).

Each change is an [audit
record](audit.md#providers-environments-catalogs-and-settings) with what the
environment was and what it is; a change to its access groups has a record of
its own. A deletion records the budgets that went with it, each key it
revoked and each webhook it deleted. Saving an environment as it already is
records nothing.

### Catalog entries

Each catalog list names entries as `name`, or as `name@source` when more
than one source has an entry of that kind and name; a bare name that
several sources hold is refused with the forms to use, such as
`pdf is in sources a, b: write pdf@a or pdf@b`. A name that matches
nothing is refused too (`no skill named nope`), and so is one entry named
twice.

**A saved reference stays bound** to the entry it named. Saved again the
same way, it keeps that entry even if another source has since added an
entry of the same name; written differently, it is looked up again.

An entry is added only when its source's sync has been
[applied](catalogs.md#apply) and it is neither
[quarantined](catalogs.md#quarantine) nor removed from its source. One the
environment lists already stays when it is quarantined or removed later,
and `catalog_status` says so: one row per reference, with `kind`,
`reference` as saved, the `source` and `name` it is bound to, and
`quarantined` and `removed`. Toolkits are listed there too.

A source can't be deleted while an environment lists one of its entries
(409 `in_use`, naming the environment).

### OAuth scopes

An environment can narrow what Sekisho asks a remote MCP server for:

```json
{"mcp_servers": [{"server": "issues", "scopes": ["read:issues"]}]}
```

Where the catalog entry has
[`oauth_scopes`](catalogs.md#sign-in-and-instructions), each of these must
be one of them, or the save is refused at `mcp_servers[0].scopes`, in
[Git mode](#git-mode) too. A local server, and one with `sign_in: none`,
takes no `scopes`. Toolkits have none: to narrow a server that only a
toolkit brings, list it in the environment too. Its tools are still the
union of both.

If an applied catalog update later drops a scope, the environment still
lists it, and its next save is refused until you remove it. A server is
asked for scopes when someone [connects](mcp.md#scope-caps) to it.

### What an environment delivers

`delivered` is what the environment gives its coding tools: its own
entries, then those only its toolkits bring, **each entry once**. A
quarantined toolkit brings nothing; what the environment lists itself, or
gets from another toolkit, stays. Toolkits themselves aren't delivered.

Instructions keep their order: the environment's own first, then each
toolkit's in the order the toolkits are listed, an instruction already
delivered skipped. An environment listing `[b, a]` with toolkits `t1`
(`[a, c]`) and `t2` (`[d]`) delivers `b, a, c, d`. **All of them together
are at most 16 KiB** (16,384 bytes, at their applied versions): a save
over it is refused with the total, such as

```text
instructions: the environment and its toolkits deliver 16400 bytes of instructions; at most 16384
```

and a catalog [apply](catalogs.md#apply) that would take an environment
over it keeps the instruction's or toolkit's last version.

| Field | Meaning |
|---|---|
| `kind`, `source`, `name` | The entry |
| `tools` | An MCP server's allowed tools: the union of what the environment and each toolkit allow, sorted; `null` when any of them allows every tool |
| `scopes` | The OAuth scopes the environment itself narrows an MCP server to; left out when it doesn't |
| `listed` | The environment lists it itself |
| `via` | The toolkits that bring it, as `<source>/<name>` |
| `quarantined`, `removed` | As in `catalog_status`; delivery leaves a quarantined entry out ([Quarantine](catalogs.md#quarantine)) |

Machines read what an environment delivers from its delivery document
([What `sekisho use` reads](#what-sekisho-use-reads)), and
[`sekisho use`](cli.md) writes it into each coding tool. The gateway's MCP
endpoint and A2A routes are described in [The gateway](gateway.md).

### Default models

Each coding tool starts on its own default model, which the environment
may not serve. An environment therefore has a default for each API
format, chosen from its models:

- a default named in `default_models` must be one of `models`, and every
  API of its format must reach it: for `openai`, both Chat Completions and
  the Responses API, so not Claude on an Anthropic provider (Codex sends
  Responses, which can't reach it); for `gemini`, a Gemini provider's
  model ([The gateway](gateway.md));
- a format with no default named uses the first of `models` that it
  reaches, and has none when no listed model is reached.

`effective_default_models` answers each format's default as named or as it
falls back, and `small`: the `small_model` when one is named, else `null`
(tools then use their default model). A model named as a default can't be
deleted, since it is one of the environment's models.

[`sekisho use`](cli.md#installing-an-environment) writes these into each
coding tool, so it starts on a model the environment serves. Claude Code
starts on the `anthropic` default, which also stands behind its `opus` and
`sonnet` aliases and its subagents, and uses the small model for `haiku`
and background work (the default when there is none, or when the Anthropic
API can't reach it). An environment with no `anthropic` default writes no
model settings for Claude Code.

### Labels

Labels are free-form, such as `"cost-centre": "4711"`. At most 32; a key
is 1–63 lowercase letters, digits, `.`, `_` or `-`, starting and ending
with a letter or digit, and keys starting with `sekisho` are reserved; a
value is 1–256 characters with no control characters and no space at
either end. In YAML a number or `true` is read as its text.

Each [model call's record](budgets-and-spend.md#what-is-kept-of-each-call)
keeps the labels its environment had when the call started.

### YAML

The same environment can be written as YAML, the format Git mode and
[`sekisho check`](cli.md#checking-a-catalog-or-environments-with-sekisho-check)
read. `PUT` with `Content-Type: application/yaml`
takes it, and `GET` with `Accept: application/yaml` answers it:

```yaml
api_version: sekisho/v1alpha1
kind: Environment
name: data-team
description: The data team
access_groups:
- data
models:
- claude-sonnet-4-5
- gpt-5
default_models:
  openai: gpt-5
labels:
  cost-centre: '4711'
mcp_servers:
- github
- server: docs@platform
  tools:
  - search
toolkits:
- finops
```

In YAML, `api_version` and `kind` are required, and the fields Sekisho
sets (`owner`, `id`, timestamps, `effective_default_models`,
`catalog_status`, `delivered`) are refused. `GET` leaves out empty lists
and unset defaults, and what it writes reads back to the same environment.

### Git mode

In Git mode, environments are kept as YAML files in one repository, and
Sekisho applies each new commit. Changes go through pull requests on
GitHub (github.com or GitHub Enterprise Server), so they are reviewed
where your code is. The API stops editing environments while it is on.

Turn it on, or change its settings, with `PUT /api/v1/git-mode`:

```bash
curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/git-mode \
  -d '{"url": "https://github.com/acme/sekisho-environments.git",
       "folder": "environments", "token": "...", "github_token": "..."}'
```

| Field | Required | What it is |
|---|---|---|
| `url` | yes | The repository's `https://` URL, as for a [catalog source](catalogs.md#sources); its last two path segments are the GitHub repository (`owner/name`) |
| `ref` | no | The branch to follow; without one, the default branch. Pull requests are opened against it |
| `folder` | no | The folder holding the environment files; without one, the root |
| `username`, `token` | no | What reads the repository, as for a catalog source. A `PUT` without `token` clears it |
| `allow_private_network` | no | `true` lets the Git host and GitHub's API be on a [private or local address](running.md#private-and-refused-addresses) |
| `github_api_url` | for other hosts | GitHub's REST API: `https://api.github.com` for `github.com` (the default), or GitHub Enterprise Server's, such as `https://ghe.example.com/api/v3` |
| `github_token` | yes | Opens pull requests. A fine-grained token for that repository alone, with read and write access to **Contents** and **Pull requests**. Sealed in the database and never answered back |

Every `PUT` replaces all the settings. Git mode reads the repository
through a catalog source named `environments` (a name no other source
can take), synced every minute; the admin who turns Git mode on owns the
environments it creates, until a `PUT` by another admin, or
[offboarding](people-and-sign-in.md#offboarding), hands that to someone
else. `GET /api/v1/git-mode` answers `{"enabled":
false}` when it is off, and otherwise its settings (`source`, as a
catalog source answers, without tokens), `github_api_url`,
`has_github_token`, `enabled_by`, `enabled_at` and `latest_sync`.

**The files** are every `.yaml` or `.yml` file in the folder (and the
folders under it, hidden ones skipped) whose `kind` is `Environment`, in
the [YAML format](#yaml): one environment each, with `api_version` and
`kind`, and without an owner. Other YAML is left alone, and two files
naming one environment are both refused.

**Each sync** reads the newest commit and saves every environment it
holds, each file on its own, as a `PUT` would; no apply is needed. Its
report, in `latest_sync.environments`, has three lists:

- `applied`: the environments saved;
- `refused`: the files that couldn't be, as `{"path", "name", "fields"}`,
  each field with its message, such as a model that doesn't exist. **The
  environment stays as it was**;
- `not_in_git`: environments whose files are gone. **A sync never deletes
  an environment**: it stays, and can now be deleted with `DELETE`.

**While Git mode is on**, `PUT /api/v1/environments/{name}`, creating one
from an [Obot virtual server](catalogs.md#virtual-servers), and `DELETE`
of an environment whose file is in Git answer 409, pointing to
proposals. `PATCH` still changes an owner, since owners aren't in Git.

**Proposals.** `POST /api/v1/environments/{name}/proposals` opens a pull
request:

- `{"environment": {...}}` with the environment as JSON, or
  `{"environment": "<YAML>"}` with its YAML, proposes it as the
  environment's new file. It is checked as a save would be first (422 with
  every problem, and nothing reaches GitHub); nothing is saved;
- `{"delete": true}` proposes deleting the environment's file.

The file is the one the environment was read from, or
`<folder>/<name>.yaml` for a new one. Sekisho makes a branch
`sekisho/<name>-<8 hex>` off the followed branch, commits the change
there, and opens a pull request whose description names the admin who
proposed it by email, so keep the repository private if that matters.
The answer (201) is `{"number", "url"}`. When the pull
request is merged, the next sync applies it. GitHub's refusals, such as
a token without the permissions above, answer 503 with GitHub's message.

Each commit Git mode applies is an [audit
record](audit.md#providers-environments-catalogs-and-settings), with the commit
before and after, and so is each environment it changed. A proposal isn't one:
it changes nothing in Sekisho.

`DELETE /api/v1/git-mode` turns Git mode off: its source and syncs go,
the environments stay as ordinary ones, and the API edits them again.

Check a pull request before merging it with
[`sekisho check --kind environments`](cli.md#checking-a-catalog-or-environments-with-sekisho-check)
in CI: it reads each environment file as Git mode would, refuses one
that a sync would refuse, and with `--server` says whether every entry
it lists names one catalog entry.

### Owners

`PATCH /api/v1/environments/{name}` with `{"owner": "<user ID>"}` hands the
environment to another owner, an enabled user, and changes nothing else;
it takes no other field. [Offboarding](people-and-sign-in.md#offboarding)
hands a person's environments over too.

## The environments you may use

`GET /api/v1/me/environments` lists the environments anyone signed in may
use (one of their groups is among the access groups), with each one's
name, description, notice and models. Being an admin gives no access of its
own: admins are listed the environments their groups give them.

## What `sekisho use` reads

`GET /api/v1/me/environments/{name}/delivery` answers everything a machine
installs for one environment, as one JSON document. It is for anyone who
may use the environment, and for that environment's own
[keys](#environment-keys) (so CI can install with `SEKISHO_KEY`). Anyone
else, an admin outside the environment's access groups and a key of
another environment included, gets the same 404 as for an environment that
doesn't exist, so the answer tells nobody which environments exist.

```bash
curl -s -H "Authorization: Bearer $TOKEN" \
  https://sekisho.example.com/api/v1/me/environments/data-team/delivery
```

| Field | Meaning |
|---|---|
| `environment`, `notice` | The environment's name, and the notice shown to people who start using it |
| `revision` | SHA-256 in hex of the rest of the document: it changes when anything delivered changes (a model, a default, an applied sync, a quarantine, the package registries, the notice), and only then |
| `gateway_url` | `<SEKISHO_GATEWAY_URL>/env/<name>`, the base of the environment's model routes ([Running Sekisho](running.md#settings)) |
| `models` | The environment's models in its order, each `{name, apis}`: the client APIs that reach it through the gateway (`messages`, `chat_completions`, `responses`, `gemini`; [The gateway](gateway.md)) |
| `defaults` | `{anthropic, openai, gemini, small}`: each format's default model with its fallback, as `effective_default_models` ([Default models](#default-models)) |
| `mcp` | The environment's [MCP endpoint](mcp.md) when it has a remote MCP server or an A2A agent, else `null`: its `url`, and `client_ids`, the [client Sekisho registered](mcp.md#pre-registered) for each coding tool, by the tool's name. An older server sent one `client_id`, which `sekisho use` still reads |
| `entries` | What the environment [delivers](#what-an-environment-delivers), each entry once, at its applied revision: `kind`, `source`, `name`, `commit`, `digest`, `applied_at`, `tools` (an MCP server's allowed tools, `null` for all), `spec` (the entry's definition, as the catalog read it) and `files` |
| `quarantined` | Entries the environment delivers that are quarantined, each `{kind, source, name}`: they are left out of `entries`, and a machine removes them |
| `registries` | `{npm, python}`: the install's [package registries](catalogs.md#package-registries), or `null` |

An entry is in `entries` once its source's sync is applied; an entry gone
from its source keeps its last revision. Toolkits never appear: their
members do.

### Files

Each entry's `files` lists `{path, sha256, size, executable}`, sorted by
path. A machine fetches each file by its hash:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -o SKILL.md \
  https://sekisho.example.com/api/v1/me/environments/data-team/blobs/<sha256>
```

The answer is the file's bytes (`application/octet-stream`, `Cache-Control:
private, max-age=31536000, immutable`, since a hash's content never
changes). Only files of the entries the environment delivers now are
answered: a file of another environment's entry, of a quarantined entry, a
hash Sekisho doesn't have, or one that isn't 64 lowercase hex digits all
get the same 404. Nothing is fetched from Git hosts: Sekisho serves the
copy it pinned at sync.

## Environment keys

A key belongs to one person and one environment, and works only on that
environment's gateway routes and on the routes machines read for it: its
[delivery document and files](#what-sekisho-use-reads), its
[spend](budgets-and-spend.md#your-spend) and
[reference checks](catalogs.md#checking-references). It works as long as its owner may use the
environment: someone who leaves the environment's groups, is disabled or
is offboarded can't use their keys any more.

**For CI and other automation, use [a key an agent owns](#keys-an-agent-owns)
instead.** It belongs to no person, never uses anyone's connected accounts,
starts read-only and ends within 90 days, and its spend is the agent's. A
person's key is for that person's own work on a machine where they can't sign
in.

People make their own keys, with the CLI:

```bash
sekisho keys create data-team --name laptop --expires 90d
```

or with the API:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/me/keys \
  -d '{"environment": "data-team", "name": "laptop", "expires_at": "2027-03-01T00:00:00Z"}'
```

`sekisho keys` also lists, suspends, resumes and revokes them
([The CLI](cli.md#environment-keys)).

- `name` is up to 100 characters, without control characters, and unique
  in the environment.
- `expires_at` must be in the future and within [the limit](#how-long-a-key-lasts),
  365 days unless an admin sets another. It can be left out only when an
  admin has lifted the limit.
- `personal_connections` (`false` by default) lets the key use the accounts
  its owner connected to MCP servers. **Anyone who has such a key acts as
  its owner on those servers.** It can't be changed afterwards: make a new
  key instead.
- For an environment you can't use, or one that doesn't exist, the answer
  is the same 422, so it tells nobody which environments exist.

The answer is the key with its `token`, `sek_<id>_<secret>`. **The token is
shown only this once**: Sekisho keeps only a hash of the secret.

Every key answer has a `state`:

| `state` | Meaning |
|---|---|
| `active` | It works |
| `invalid` | Its owner may no longer use the environment, or for an agent's key its creator may not run the agent there any more, or the agent may not use the environment; it works again if they regain access before the key is [revoked after 7 days](#keys-without-access) |
| `suspended` | Paused; `suspended_by_admin` says whether an admin paused it |
| `expired` | Past `expires_at` |
| `revoked` | Ended for good |

`GET /api/v1/me/keys` lists your keys, and
`POST /api/v1/me/keys/{id}/suspend`, `…/resume` or `…/revoke` changes one
(204). A key an admin suspended can only be resumed by an admin (409), and
a revoked key stays revoked (409).

`last_used_on` in a key's answers is the last day it was used, in UTC, such as
`2027-01-31`. A key is used when Sekisho accepts it, on the gateway or on a
route a machine reads such as the delivery of an environment, even if a budget
or a limit then refuses the request. A refused key isn't used. The day is saved
about once a minute, so it may be a minute late, and one is missed now and then
when Sekisho is killed. `null` means that no use was recorded, and uses before
the upgrade to this version weren't. So don't take it alone for "never used".
For exact times, read the [records of calls](audit.md).

A key that is revoked, suspended or expires, or whose owner loses access,
is refused within about a second, and a stream already running with it is
cut about a second later: the tool keeps what it got and gets no more.
It takes longer when a replica has [trouble reaching the
database](running.md#when-the-database-doesnt-answer).

### Keys without access

**A key that has been `invalid` for 7 days is revoked for good.** Otherwise a
secret someone copied would work again when its owner got access back, months
later. It makes no difference why it is invalid: its owner, or for an agent's
key its creator or the agent, left a group, lost Run, was disabled, was
refused by the identity provider, or has a [sign-in that is no longer valid at
Dex](people-and-sign-in.md#a-token-for-an-agent). Give the access back within the 7 days and
the key works again with its old token; after that, make a new one.

Sekisho checks every hour, the first time an hour after it starts, so that after
restoring an old backup you can give people their access back first. The 7 days
start at the first check that finds the key without access, and start again
when a check finds that access is back. They go on while a key is suspended.
Each revocation is an [audit record](audit.md#changes) with the reason
`no_access`. Sekisho being unable to reach the identity provider doesn't make a
key invalid.

**Put back a group you removed by mistake within the 7 days.** That goes for
`SEKISHO_ADMIN_GROUPS` too: without it, the agents' keys made by admins who hold
no Run of their own are invalid.

### How long a key lasts

A person's key ends within 365 days. Admins read and replace that limit with
`GET` and `PUT /api/v1/key-settings`:

```json
{"max_life_days": 365}
```

It is a whole number of days from 1 to 365, or `null` for no limit. `null` has
to be written out: a body without the field is refused with 400. A new key with
no end, or one later than the limit, is refused with a 422 on `expires_at` that
names the limit. An end up to 5 minutes past the limit becomes the limit, in
case the caller's clock is ahead.

**A new limit also holds for the keys there are.** When it is set or lowered, a
person's key that would end later, or never, ends that many days from the
change. Nothing stops at once: with a limit of 30 days, people have 30 days to
make new keys. The answer says how many keys that was:

```json
{"max_life_days": 30, "keys_shortened": 12}
```

Raising or lifting the limit gives no key its old end back. A change is
[recorded](audit.md#providers-environments-catalogs-and-settings) as
`setting.changed`, with the same number.

The upgrade to this version does the same with 365 days, so a key that had no
end gets one a year after `sekisho migrate`. To find such keys before they
end, read `expires_at` in the [admin key list](#keys-for-admins).

An agent's keys have [a limit of their own](#keys-an-agent-owns), 90 days,
which this setting doesn't change.

### Narrower keys

A key can be limited to less than its environment gives: some of its models,
some of its MCP servers and A2A agents, and some of a server's tools. Give
`limits` when you make the key, with the CLI
(`sekisho keys create data-team --name build-box --expires 90d --models gpt-5 --servers mcp-servers/github/issues --tools mcp-servers/github/issues=read,list`,
[The CLI](cli.md#environment-keys)) or in the API body:

```json
{"environment": "data-team", "name": "build-box", "expires_at": "2027-03-01T00:00:00Z",
 "limits": {
   "models": ["gpt-5"],
   "entries": ["mcp-servers/github/issues", "a2a-agents/ops/weather"],
   "tools": {"mcp-servers/github/issues": ["read", "list"]}
 }}
```

- `models` are names the environment lists. `entries` are MCP servers and
  A2A agents the environment lists, as `mcp-servers/<source>/<name>` or
  `a2a-agents/<source>/<name>`. `tools` is by server, each with the server's
  own tool names (letters, digits, `_`, `.` and `-`, up to 128 characters),
  and only for a server the key can reach. A name outside what the
  environment lists is a 422 naming the field (`limits.models[0]`,
  `limits.entries[1]`, `limits.tools[mcp-servers/team/wiki].tools[2]`); nothing is made.
- **A limit only narrows.** It never reaches what the environment doesn't
  list: the tools a key may call are the ones both its list and the
  environment's `tools` for that server allow, and a server whose tools
  come to none isn't reached. A tool the environment's own list leaves out
  can't be added by a key.
- **Left out or `null` is no limit; an empty list is nothing.**
  `"models": []` reaches no model, `"entries": []` no server or agent, and a
  server with `"tools": []` no tools. It is never "all". `"limits": null`
  is no limit at all. The CLI's `--models none` and `--servers none` are the
  empty lists.
- The answer and `GET /api/v1/me/keys` show the limits, with `null` where a
  key has none. An entry shows as `{"entry": "mcp-servers/github/issues"}`,
  and with `"removed": true` once the environment or the catalog no longer
  has it: such an entry matches nothing, so it never widens the key, and
  the CLI and API keep showing it so nobody wonders where it went. A tool
  list shows the same way, as `{"entry": …, "tools": […]}`.
- Limits are fixed when the key is made. To change them, make a new key. An
  [agent's key](#keys-an-agent-owns) takes `limits` too, and rotating it
  copies them to the new key.

What a limited key gets:

- **Models.** A request for a model outside `models` gets 404
  `model_not_found`, "this key may not use model X" ([The gateway](gateway.md#when-the-gateway-says-no)).
  A [second model](gateway.md#a-request-that-names-another-model) outside it
  gets 400 `second_model_not_allowed`.
  The delivery document lists only the key's models, and no default
  that the key may not use.
- **MCP servers.** The endpoint lists only the servers in `entries`, and
  for a server with a tool list only those tools. A tool of a listed server
  that the key left out is refused as an unknown tool (JSON-RPC -32602); a
  tool of a server outside `entries` is refused as a failed send (-32603).
  Neither is asked of the server ([MCP](mcp.md#using-the-endpoint)). A
  server with a tool list serves none of its prompts, resources or tasks
  by name: a request for one is refused, and `prompts/list` and
  `resources/list` still go to every server but are cut to what the key may
  see. The delivery document lists only the key's servers, with the tools
  the key may call; a server whose tools come to none is left out of it as
  the gateway leaves it out.
- **A2A agents.** A key limited to some `entries` calls only those agents,
  on the route and on the card (404 for another, as for an agent that
  isn't there), and through Sekisho's own `ask_<agent>` and `agent_result`
  tools.

How the gateway tells the MCP route: Sekisho's hook gives the gateway a
list of the servers and tools the caller may use in an `x-sekisho-mcp-tools`
header, set by Sekisho and never taken from the client: the gateway
overwrites one a client sends, and a server never sees it. The list may not pass 64 KiB, and it reaches the gateway's inner route over HTTP/1.1 whatever the client speaks, so an HTTP/2 client gets the same limit. Nothing is ever cut short to fit, and the cap is kept
at three places:

- Making a key whose list would pass it is refused (422 on `limits.tools`).
- Saving an environment (through the API, a check of it, or Git mode's
  apply) that would take a key's list past it is refused too: 422 on
  `mcp_servers`, naming the 64 KiB and how many keys it would take past
  it, and the environment stays as it was. Such an edit adds a server to a
  key that names no servers, or drops a server's `tools` list that was
  cutting a key's longer list. A toolkit's new version, a server that comes
  back to the catalog and a quarantine that is lifted are held back the
  same way: the entry keeps its last version (or stays removed or
  quarantined), and the refusal says why. Narrow or revoke those keys
  first. Each refusal is written to the server's log as `key_limits.refused`;
  one that answers a request to the API is also [recorded](audit.md), as
  `access.refused` with the reason `key_limits`.
- The gateway refuses a request whose list has grown past it anyway (403
  `forbidden`, `reason` `limits_too_large`; for an agent's key, `agent_tools_too_many`, whose message names the agent's allowed tools).

How many tools fit depends on their names and on the servers' names: about
610 tools with 100-character names fit on one server whose name is 5 characters long, and fewer on a longer name.

### Keys an agent owns

An agent (a service account, not a person) can own keys too, so a machine
works without anyone's login. Each one records the person who made it, its
`creator`, and the rules differ from a person's key:

- It expires within 90 days of being made: `expires_at` must be in
  the future and at most 90 days away; left out, it is 90 days. Rotating a key makes a new one under
  the same limit and ends the old one within 24 hours, so a running job can
  switch over.
- It never uses anyone's connected accounts: `personal_connections` is
  always `false`.
- It **starts read-only**: of the environment's MCP servers it reaches only
  the tools their servers say are read-only, and of its A2A agents none,
  until the owner of the entry approves more ([What an agent may
  call](agents.md#what-an-agent-may-call)). Its `limits` narrow that further
  and never widen it.
- The agent must be enabled and able to use the environment, and so must
  the person who makes it.
- It works only while its creator still holds Run on the agent (directly,
  through a group, or as an admin), may use the environment and isn't
  disabled. When one of those stops being true its `state` is `invalid`:
  the model, MCP and A2A routes, the routes machines read (delivery,
  spend, reference checks) and the [admin key list](#keys-for-admins)
  all say so, and so do streams and calls already running, including an
  agent call through Sekisho's own MCP server. It works again when it is
  true again, unless that takes [7 days](#keys-without-access): then the key
  is revoked for good.
- It is revoked, and stays revoked, when its creator is
  [offboarded](people-and-sign-in.md#offboarding): the person coming back
  doesn't bring it back.
- Its spend is the agent's, not the creator's: a person budget on the agent
  counts it ([Budgets and spend](budgets-and-spend.md)).

Someone who holds Run on the agent makes them, with
`POST /api/v1/agents/{name}/keys` or `sekisho agents keys create`
([Agents](agents.md#keys)). When an admin lists an
environment's keys, an agent's key shows `agent` (the agent's name) where a
person's shows `owner_email`, with `creator` (the creator's user ID) and
`creator_email`. Each creation, rotation, suspension and revocation of an agent
key is an [audit record](audit.md#changes) about the agent, naming the key and
its creator, and never the secret. Each request the key makes is recorded as
what it is: a model call, a tool call or a call to an agent.

### Keys for admins

`GET /api/v1/environments/{name}/keys` lists every key for an environment,
with each owner's ID and email (for an agent's key, the agent's name and the
creator instead), the day it was last used (`last_used_on`) and the key's
`state`, which for an agent's key takes its creator's standing into account. `POST /api/v1/keys/{id}/suspend`,
`…/resume` or `…/revoke` changes anyone's key. Admins don't make keys for
other people: each person makes their own.

A key being made, suspended, resumed or revoked is an [audit
record](audit.md#changes) about the key's owner, whether they did it or an
admin did, with the key's limits and state before and after.
