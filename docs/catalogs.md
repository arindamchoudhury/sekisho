# Catalogs

A catalog source is a Git repository that holds MCP servers, A2A agents,
skills, plugins, prompts, [instructions](#instructions) or
[toolkits](#toolkits) of them. Sekisho reads each source at a commit, checks
every entry it finds, and keeps what it found in PostgreSQL: the entries,
their revisions and every file, so nothing is fetched from Git again.
Admins see what each sync found, apply updates, own and quarantine
entries.

What works today is the catalog itself (sources, syncs, entries, owners
and quarantine), and [environments](environments-and-keys.md#catalog-entries)
listing its entries and toolkits. Machines read what an environment
delivers, skills, plugins, prompts and instructions with their files, from Sekisho's
pinned copy ([What `sekisho use` reads](environments-and-keys.md#what-sekisho-use-reads)),
never from Git hosts, and [`sekisho use`](cli.md) writes them into the
coding tools it supports so far. Remote MCP servers are called through
each environment's [MCP endpoint](gateway.md#mcp-requests); A2A agents
at their own [routes](a2a-agents.md).

## Sources

`POST /api/v1/catalog-sources` adds a source:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/catalog-sources \
  -d '{"name": "team-skills", "kind": "skills",
       "url": "https://github.com/example/skills.git",
       "ref": "main", "folder": "skills"}'
```

| Field | Required | What it is |
|---|---|---|
| `name` | yes | 1–63 lowercase letters, digits or hyphens, starting and ending with a letter or digit. `environments` is reserved for [Git mode](environments-and-keys.md#git-mode)'s source, of kind `environments`, which is managed through `/api/v1/git-mode` |
| `kind` | yes | What the repository holds: `catalog`, `skills`, `plugins`, `prompts` or `instructions` ([below](#what-each-kind-reads)) |
| `url` | yes | The repository's `https://` URL, at most 2,048 characters, with no user name, password, query or fragment, not starting with `-` |
| `ref` | no | The branch or tag to follow (or a full `refs/…` name): 1–255 letters, digits or `. _ / -`, not starting with `-` or `/`, without `..`, `//` or `@{`. Without one, the repository's default branch |
| `folder` | no | The folder of the repository to read, such as `skills/team`: the same characters, without `.` or `..` parts. Without one, the root |
| `username` | no | Sent with `token`; without one, `x-access-token` (what GitHub expects). At most 255 characters, no spaces, control characters or `:` |
| `token` | no | A token that can read the repository, at most 4,096 characters, no spaces or control characters. Sealed in the database, sent only to that repository, and never answered back: answers say `has_token` |
| `allow_private_network` | no | `true` lets the repository's host, and the registries, MCP servers and agents its entries name, be on a [private or local address](running.md#private-and-refused-addresses). Default `false` |

The answer (201) is the source. Its first sync starts at once and
**applies itself**: environments use what it found. Every invalid field is
listed at once (422); a name that is taken is 409.

| Route | Does |
|---|---|
| `GET /api/v1/catalog-sources` | Every source, by name |
| `GET /api/v1/catalog-sources/{name}` | One source |
| `PATCH /api/v1/catalog-sources/{name}` | Change `url`, `ref`, `folder`, `username`, `token` or `allow_private_network`; `null` clears `ref`, `username` or `token`. The name and kind never change |
| `DELETE /api/v1/catalog-sources/{name}` | Delete it, with its syncs and entries (204); 409 `in_use` while an [environment](environments-and-keys.md#catalog-entries), or a [toolkit](#toolkits) of another source, lists one of its entries |

A source answers its settings and:

| Field | What it is |
|---|---|
| `has_token` | Whether a token is stored; the token never is |
| `added_by` | Who added it; its entries' owner until changed ([Owners](#owners)) |
| `applied_commit` | The commit environments use |
| `latest_sync` | The latest sync: `id`, `started_at`, `finished_at`, `commit`, `outcome` (`ok`, `unchanged` or `failed`), `error`, `applied_at` |
| `pending` | The latest successful sync waits for an [apply](#apply) |
| `syncing` | A sync of it is running |
| `updated_at` | When its settings last changed |

Changing the URL of a source that has a token needs the token again (or
`"token": null`), so nobody can send a stored token somewhere new. A new
URL, ref or folder makes the next sync due at once.

## Syncs

Every source is synced again `SEKISHO_CATALOG_SYNC_INTERVAL` after its
last sync (an hour by default; [Running](running.md#settings)). Sekisho
looks for due sources every 30 seconds and syncs one at a time; with
several replicas, each source is synced by one of them.
`POST /api/v1/catalog-sources/{name}/sync` syncs one now: 202 with the
source, or 409 `conflict` while a sync of it is running.

A sync asks Git for the ref's commit, checks it out, reads it, pins what
its entries name ([Exact versions](#exact-versions-and-image-digests),
[Agent cards](#a2a-agents-and-their-cards)) and records what it found.
When the ref hasn't moved, a `skills`, `prompts`, `instructions` or `environments` source
records `unchanged` without reading anything; `catalog` and `plugins`
sources are read again, since their images and cards live outside Git.
A sync running when an admin changes the source's settings read the old
URL, ref or folder: it is recorded as failed, and the next sync, due at
once, reads the source as it is now.

`GET /api/v1/catalog-sources/{name}/syncs/latest` is the latest sync's
report (404 before the first):

| Field | What it is |
|---|---|
| `id`, `started_at`, `finished_at`, `commit` | Which sync, and the commit it read |
| `outcome` | `ok`, `unchanged` or `failed` |
| `error` | Why it failed. A failed sync changes no entry |
| `applied` | Environments use what it found |
| `new`, `updated`, `unchanged` | The entries it found, each `{"kind", "name"}` |
| `missing` | The source's entries it didn't find; an apply marks them removed |
| `refused` | What it didn't take, and why: `{"path", "kind", "name", "reason"}`, `kind` and `name` when known |
| `warnings` | What it took with a remark: `{"path", "message"}`, such as an ignored field or a hidden character that doesn't refuse |
| `vmcps` | Obot virtual MCP servers it found ([Importing Obot catalogs](#importing-obot-catalogs)) |

Kinds in reports and entries are `mcp_server`, `a2a_agent`, `skill`,
`plugin`, `prompt`, `instruction` and `toolkit`.

A source's first sync, and each one that finds new or changed entries or
misses others than the last one did, is also an [audit
record](audit.md#providers-environments-catalogs-and-settings) with its commit
and counts. So is each apply, with the commit before and after and the entries
it changed. Adding, changing or deleting a source is recorded too, never with
its token.

**Anything Sekisho can't read with certainty is refused, never guessed.**
A refused entry keeps the revision environments use, and so does an entry
whose file or folder can't be read at all: a broken file never removes
entries. Two entries of one kind with the same name in one source are
both refused.

### Apply

Only a source's first sync applies itself. Later ones wait:
`POST /api/v1/catalog-sources/{name}/apply` applies the latest successful
sync, and answers what changed:

```json
{"updated": [{"kind": "skill", "name": "pdf"}], "removed": [], "refused": []}
```

`updated` entries now use the revision that sync found; `removed` ones
weren't found and are marked removed. `refused` lists, as in a sync
report, entries left on the version they had because another source
applied their [name](#names) first since the sync, or because their new
version would take an environment over its
[16 KiB of instructions](#instructions) (an instruction, or a toolkit
that brings some; the reason names each environment and its total), or
would take a key's list of tools past the 64 KiB a
[narrower key](environments-and-keys.md#narrower-keys) may have (a toolkit
that brings servers, or a removed server that comes back; the reason names
the cap and how many keys). It is 409 when there is nothing to apply.

### How Sekisho reads Git

Sekisho runs the system `git` (2.37 or later; [Running](running.md)),
hardened:

- `https://` only, no redirects, no submodules fetched, no hooks, symlinks
  written as plain files, and no system, global or user Git configuration;
  the server's proxy and `GIT_*` settings never reach it;
- symlinks and submodules are found in Git's own record of the commit,
  since the checkout holds neither as such, and refuse what holds them
  ([below](#what-each-kind-reads));
- the host's addresses are checked first and Git is pinned to them, so DNS
  can't move it. Private and local addresses are refused unless
  `allow_private_network` is set, and others, such as cloud metadata
  addresses, always ([the
  ranges](running.md#private-and-refused-addresses));
- the token goes in an `Authorization: Basic` header (`username:token`),
  never in the URL or on the command line, and is removed from every error
  and report Sekisho stores;
- a checkout over 100 MiB, or a sync over 5 minutes, fails.

## What each kind reads

Whatever the kind, an entry's files are read only from inside its folder:
a symlink or a submodule anywhere in an entry, or a path that leaves the
repository, refuses it, and so does a catalog or environment file that is
a symlink. `catalog`, `plugins` and `prompts` sources skip hidden folders
(starting with `.`); a `skills` source searches every folder but `.git`,
so skills under `.claude/skills` are found.

| Limit | Value |
|---|---|
| One file | 10 MiB |
| One entry's files | 50 MiB and 5,000 files |
| A `SKILL.md` | 1 MiB |
| A plugin's manifest or a marketplace file | 5 MiB |
| Catalog files in one `catalog` source | 1,000 (more fails the sync) |
| An instruction | 4 KiB (4,096 bytes) |
| The instructions one environment delivers | 16 KiB (16,384 bytes) |
| An A2A agent's card | 1 MiB |

### `catalog`: MCP servers, A2A agents and toolkits

A `catalog` source holds YAML or JSON files with one item or a list of
items each. Which files are read is chosen as Obot chooses them: the
patterns in `.obotcatalogs` (one a line, `#` comments; without it
`*.json`, `*.yaml` and `*.yml`), less those in `.ignoreobotcatalogs`. A
pattern without `/` matches a file name at any depth; one with `/` matches
a path from the folder's root.

**Obot's format** is read as Obot reads it. Each item is an MCP server,
named by its `entryKey` or `name` made lowercase, other characters turned
into `-`, at most 64 characters. Its runtime is one of:

| Runtime | What Sekisho takes |
|---|---|
| `npx` | `npxConfig.package` at one exact version, and `args` |
| `uvx` | `uvxConfig.package` at one exact version, `command` and `args` |
| `containerized` | `containerizedConfig.image`, `command`, `args`, `port` and `path`; the image is pinned to a digest at sync |
| `remote` | `remoteConfig.fixedURL`: `https://`, [without a query](#remote-mcp-server-urls). `urlTemplate`, `tunnelName` and `remoteConfig.headers` (move them to `config`) are refused |
| `openapi`, `composite` | Refused: Sekisho can't deliver them |

Configuration fields (`config`) keep their name, description, key, whether they are required, and a prefix;
each needs a `usage` of `env` or `header`. A **sensitive value** written
in the catalog is refused, since delivered files hold no secrets. So is a
**fixed value for a variable that changes which package is installed or
what runs**, as it would undo exact versions: names starting with
`NPM_CONFIG_`, `YARN_`, `PNPM_`, `BUN_`, `UV_`, `PIP_`, `PYTHON`, `LD_`
or `DYLD_`, and `NODE_OPTIONS`, `NODE_PATH`, `COREPACK_NPM_REGISTRY` and
`NPM_TOKEN`, in any case. A person may still give such a variable their
own value.
`userAllowed` is refused; `options` and `secretBinding` are ignored with a
warning. Fields only Obot's hosting uses are ignored with a warning:
`resources`, `minObotVersion`, `maxObotVersion`, `injectObotHeaders`, and
a runtime's `egressDomains`, `denyAllEgress`, `startupTimeoutSeconds` and
`healthzPath`. Other unknown fields are ignored, as Obot ignores them.

**Sekisho's format** (`apiVersion: sekisho/v1alpha1`) refuses unknown
fields. Like Obot's, a file holds one item or a list of them (not several
YAML documents). An MCP server gives exactly one of `remote`, `npx`, `uvx`
or `container`:

```yaml
- apiVersion: sekisho/v1alpha1
  kind: MCPServer
  name: github
  description: GitHub's MCP server.
  container:
    image: ghcr.io/github/github-mcp-server:v0.20.1
    args: [stdio]
  config:
    - name: GitHub token
      key: GITHUB_PERSONAL_ACCESS_TOKEN
      usage: env
      sensitive: true
      required: true
- apiVersion: sekisho/v1alpha1
  kind: MCPServer
  name: fetch
  npx:
    package: "@example/fetch-mcp@1.4.2"
    args: ["--quiet"]
- apiVersion: sekisho/v1alpha1
  kind: MCPServer
  name: docs
  remote:
    url: https://mcp.example.com/mcp
```

`uvx` takes `package` (such as `mcp-server-time==2026.1.0`), `command` and
`args`; `container` takes `image`, `command`, `args`, `port` and `path`.

An A2A agent names its `url`, and `card_url` when its card isn't at the
usual place:

```yaml
apiVersion: sekisho/v1alpha1
kind: A2AAgent
name: billing
description: Answers questions about invoices.
url: https://agents.example.com/billing
```

A [toolkit](#toolkits) is `kind: Toolkit` in the same format.

#### Remote MCP server URLs

In either format, a remote MCP server's URL can't have a query, a user name
or a fragment. agentgateway, which will call these servers, keeps only the
path of a URL, so a query would be silently dropped. An encoded `?` (`%3F`)
is part of the path and is accepted. A2A agent URLs may have a query. An
entry applied before this rule stays as it is.

#### Sign-in and instructions

A remote server in Sekisho's format may also say how Sekisho treats it.
`sign_in` and `oauth_scopes` apply when people
[connect](mcp.md#connecting-your-accounts) and at the MCP endpoint.
A server's instructions reach the model only with `instructions: keep`
([which ones, and when](mcp.md#servers-instructions)).

```yaml
apiVersion: sekisho/v1alpha1
kind: MCPServer
name: issues
remote:
  url: https://mcp.example.com/issues
oauth_scopes: [read:issues, write:issues]
sign_in: oauth
instructions: keep
```

| Field | Meaning |
|---|---|
| `oauth_scopes` | The most Sekisho may ask the server for. Left out, there is no cap. An empty list, a repeat and anything but an RFC 6749 scope are refused. An environment can [narrow it](environments-and-keys.md#oauth-scopes) |
| `sign_in` | `auto` (the default) as the server asks, `oauth`, or `none` for a server that works without sign-in but also offers it. `none` takes no `oauth_scopes` |
| `instructions` | `drop` (the default) or `keep`. A server's `instructions` are text it writes for the model. **Without `keep`, they never reach a tool**; `keep` it only for a server whose text you trust, as you review the entry. Kept text is limited to 4,096 UTF-16 units and refused if it holds hidden characters ([how it is shown](mcp.md#servers-instructions)) |

A local server takes none of `oauth_scopes`, `sign_in` and
`instructions: keep`: a tool talks to it directly. Obot's format has no
such fields, so its servers get the defaults.

An A2A agent may set `caller_identity: true` (off by default): Sekisho will
tell that agent who is calling, in a signed token, and lets it be asked
for `ListTasks` ([A2A agents](a2a-agents.md#telling-the-agent-who-calls)). An
agent that is a Sekisho agent's address is told whatever this says.

### `skills`

A skill is a folder with a `SKILL.md` that is a regular file, read by
Obot's rules (the [Agent Skills](https://agentskills.io) format): its YAML
frontmatter's `name` equals the folder's name and follows the entry name
rules; `description` has 1–1,024 characters; `compatibility`, if any, at
most 500. The skill is its folder's files. A skill's folder isn't searched
for more skills, and a `SKILL.md` at the source's root is refused: a skill
needs a folder of its own.

### `plugins`

A Claude Code marketplace: `.claude-plugin/marketplace.json` lists the
plugins, each from a folder of the same repository. A plugin from another
repository (`github`, `url`, `git-subdir` sources) is refused: add that
repository as a source of its own. Without a marketplace, the root or each
top-level folder with a manifest (`.claude-plugin/plugin.json`, or
`plugin.json` as APM writes it) is a plugin.

A plugin's MCP servers (its manifest's `mcpServers`, or `.mcp.json`) are
checked by the program they start, known by its file name (so
`/usr/bin/npx` and `npx.cmd` are `npx`):

- a package runner must name one exact package, with no option that
  changes where it comes from: `npx`, `bunx`, `pnpm dlx`, `yarn dlx` and
  `npm exec` (or `npm x`) an npm package such as `pkg@1.2.3`; `uvx`,
  `uv tool run` and `pipx run` a Python package such as `tool==1.0`;
- `docker` must be `docker run` with one image (pinned to its digest at
  sync) and only these options: `-i`, `-t`, `--rm`, `-d`, `-e`/`--env`,
  `--env-file`, `-v`/`--volume`, `--mount`, `--name`, `--network`,
  `-p`/`--publish`, `-w`/`--workdir`, `--entrypoint`, `-u`/`--user`,
  `--platform` and `-l`/`--label`. These can mount the developer's files
  or use the host's network: review them as you would the plugin's code;
- a shell given a command line to run (`sh -c`, `bash -lc`, `cmd /c`,
  `powershell -Command`) is refused, since Sekisho can't check what it
  runs; a shell running a script among the plugin's files is allowed;
- any other program (`node`, `python`, a script) isn't checked: it runs
  what the plugin holds, or whatever it fetches itself. Review such
  plugins before you add them.

A server's `env` can't set the variables above that change which package
is installed. Otherwise the plugin is refused.

**APM bundles** are checked as `apm install` checks them: every file that
`apm.lock.yaml`'s `pack.bundle_files` lists is present with its SHA-256,
and no other file is, but `apm.lock.yaml` and `plugin.json`. A bundle that
fails is refused, with every problem.

### `prompts`

Every Markdown file but `README.md` (in any case) is a prompt, named by
its file name without `.md`, which must follow the entry name rules.

### `instructions`

An instruction is text every session of a coding tool loads, such as a
team's coding standards. Each Markdown file at the top of the source's
folder, but `README.md` (in any case) and hidden files, is one, named by
its file name without `.md`. Files in subfolders and other files are
ignored. An instruction is refused when it

- isn't UTF-8 text, or is empty;
- starts with frontmatter (a first line of `---`): Sekisho writes each
  tool's own, so an instruction is plain Markdown;
- is over 4 KiB (4,096 bytes);
- holds any invisible character: zero-width ones (U+200B–U+200D,
  U+2060, and U+FEFF anywhere), direction marks and bidirectional
  controls (U+061C, U+200E, U+200F, U+202A–U+202E, U+2066–U+2069) or tag
  characters (U+E0000–U+E007F). The reason names the code point, line and
  column, never the text.

These are stricter than for [other entries](#hidden-characters): an
instruction is in the model's context in every session, where text a
person can't see could steer it unnoticed. The same checks run again on
the machine at `sekisho use`.

An instruction's first heading, if it starts with one, is its
`description`. [Environments and toolkits](environments-and-keys.md#catalog-entries)
list instructions in order; an environment delivers at most 16 KiB of
them, its own and its toolkits' together. A save over that is refused
(422), and an [apply](#apply) that would take an environment over it
keeps the instruction's or toolkit's last version.

**Writing instructions that help.** Studies of coding agents find that
instruction files add little to task success and raise the cost of every
session; generated ones did slightly worse than none, people's own a
little better. Agents do follow specific instructions (which command to
run, which tests, a practice the code doesn't show), and they follow
stale ones too. So:

- keep them few and short: the 16 KiB is a ceiling, not a target, and
  every session pays for them beside the repository's own `AGENTS.md` or
  `CLAUDE.md`;
- say what the agent can't find in the code: the commands to run,
  conventions the code doesn't show, what not to touch;
- write them yourselves rather than generating them, and keep them
  current: change the instruction when the practice changes;
- put long material, how-tos and reference in a [skill](#skills)
  instead, which a tool loads only when it's needed.

An instruction's `@path` text (such as `@docs/style.md`) is read by
Claude Code, Gemini CLI and Qwen Code as an import of that file of the
project, as in their own instruction files.

### Names

An entry's name is 1–64 lowercase letters and digits, with single hyphens
between them. Two sources may hold entries of the same name: their
addresses differ by source.

Except **skills and local MCP servers** (those that run with npx, uvx or a
container): their names are unique across the whole install. These are
the names a coding tool shows with no source in front. Gemini CLI, Qwen
Code, OpenCode, Kilo CLI and Pi have one flat list of skills and keep one
of two that share a name without saying so, and a local server's name is
the key of its entry in each tool's MCP config. So a sync refuses a skill,
or a local server, whose name another source already holds with an
applied version (removed upstream or not), with the reason

```text
skill "deploy" is already source "team-skills"'s; skills' names are unique across the install
```

and the entry applied first keeps the name. A remote MCP server can share
a name with a local one, or another remote one: it's reached through the
environment's own endpoint. Deleting the holding source frees the name
for the next sync. The skills and servers inside a plugin belong to the
plugin and don't count.

### Exact versions and image digests

An npm package names one exact version (`name@1.2.3`, `@scope/name@1.2.3`),
a Python package one (`name==1.0`, or `name@1.0` as `uvx` writes it),
never a range, tag, wildcard, URL, Git or path. A container image may name
a tag; each sync resolves it to a digest at its registry
(`image:tag@sha256:…`), and the digest is what the entry holds. An image
without a tag is `latest`. A registry that wants a password gets the one
[set for its host](#registry-credentials).

### How a local server starts on a machine

An exact version pins the package, but not the packages it depends on. So
a machine also holds each runner to the time the entry's version was
applied, where the runner has an absolute cutoff:

| Runner | How the applied time is passed |
|---|---|
| `npx` | `npx --yes --before=<time> <package> …` |
| `npm exec` | `npm exec --before=<time> …` |
| `uvx` | `uvx --exclude-newer <time> <package> …` (or `--from <package> <command>`) |
| `uv tool run` | `uv tool run --exclude-newer <time> …` |
| `pipx run` | `UV_EXCLUDE_NEWER` and `PIP_UPLOADED_PRIOR_TO` in its environment, which reach both its uv and its pip backend |
| container | `docker run --rm -i <image>@<digest> …`, never a tag; Docker Hub images as `docker.io/…`, so a registry mirror applies |

`<time>` is RFC 3339 in UTC, such as `2026-11-01T10:00:00Z`. `bunx`,
`pnpm dlx` and `yarn dlx` take only relative ages, so they get no cutoff:
the package is still exact, and one warning lists them.

The [package registries](#package-registries) go into each server's
environment: `NPM_CONFIG_REGISTRY` for npm runners, `UV_DEFAULT_INDEX`
and `PIP_INDEX_URL` for Python ones.

A configuration field becomes an environment variable of the server: a
fixed value as written, and anything else (always a sensitive one) as a
reference to the same variable in the person's own environment, such as
`${GITHUB_TOKEN}`. A sensitive value is never written to a file. A
container gets each one as `-e <name>`. Header fields are for remote
servers only.

Not started on machines: a container that serves on a port (a coding
tool can only start a server it talks to on stdin and stdout), and an
image without a digest; each is listed with a warning. Remote servers are
reached through the environment's endpoint instead.

### A2A agents and their cards

Each sync fetches an agent's card from its `card_url`, or else
`<url>/.well-known/agent-card.json` (A2A v1.0), then
`<url>/.well-known/agent.json` (v0.2) when that is missing. The card must
be a JSON object of at most 1 MiB with a `name` and either v1.0's
`supportedInterfaces` or v0.3's `url`, without hidden characters. The
checked card is kept with the entry's revision, so a changed card shows
as an update.

Sekisho serves callers a card of its own made from the pinned one, and
calls the agent at the card's JSON-RPC interface on the entry's origin:
[A2A agents](a2a-agents.md) says how, and what an entry's `a2a` object
shows when it can't.

### Hidden characters

Every text file of an entry, and every catalog file, is scanned for
hidden characters, sorted as APM's content scanner sorts them:

- **refused**: bidirectional embeddings, overrides and isolates
  (U+202A–U+202E, U+2066–U+2069), tag characters (U+E0001–U+E007F) and
  supplementary variation selectors (U+E0100–U+E01EF);
- **listed as warnings**, with the file, line and column (an
  [instruction](#instructions) refuses several of these too): zero-width
  characters and direction marks (U+200B–U+200F), word joiners and
  invisible operators (U+2060–U+2064), deprecated format characters
  (U+206A–U+206F), the soft hyphen, the Arabic letter mark, variation
  selectors (U+FE00–U+FE0E), interlinear annotations (U+FFF9–U+FFFB), and
  a byte order mark anywhere but the start.

## Entries

| Route | Does |
|---|---|
| `GET /api/v1/catalog/{kind}` | The entries of a kind: `mcp-servers`, `a2a-agents`, `skills`, `plugins`, `prompts`, `instructions` or `toolkits` |
| `GET /api/v1/catalog/{kind}/{source}/{name}` | One entry, with its revisions and their files |
| `PATCH /api/v1/catalog/{kind}/{source}/{name}` | Change its `owner` |
| `GET /api/v1/catalog/{kind}/{source}/{name}/files/{path}` | A file of its applied revision |
| `POST`, `DELETE /api/v1/catalog/{kind}/{source}/{name}/quarantine` | Quarantine it, or lift that |

An entry answers:

| Field | What it is |
|---|---|
| `kind`, `source`, `name` | Its address |
| `path` | Where in its source the latest sync found it |
| `owner` | Its owner's user ID |
| `applied` | The revision environments use: `id`, `commit`, `digest`, `applied_at`. `null` until its source's sync is applied |
| `pending` | A newer revision waiting for an apply, or `null` |
| `removed_at` | When an apply found it gone |
| `quarantine` | `{"reason", "by", "at"}` while quarantined, else `null` |
| `toolkits` | The toolkits whose applied revision lists it, as `"<source>/<name>"` |
| `environments` | The environments that list it themselves |

One entry's answer also gives each revision's `spec` (what Sekisho read:
its `kind`, description, runtime and so on) and `files` (`path`, `size`,
`sha256`, `executable`), and its `quarantine_history`: every period in
quarantine, with who quarantined and lifted it, and when. A toolkit's
revisions also give their `members` ([Toolkits](#toolkits)).

A file is answered as `application/octet-stream`, never to be shown in a
browser. A revision's digest covers its spec and every file, so two syncs
that found the same thing share one revision.

### Owners

An entry's owner is, at first, the admin who added its source.
`PATCH` with `{"owner": "<user ID>"}` hands it to someone else, who must
exist and not be disabled (else 422). [Offboarding](people-and-sign-in.md#offboarding)
hands a person's entries to their new owner, with the sources they added.
An entry a later sync finds is owned by whoever added its source, or
whoever it was handed to. A new owner given with `PATCH` is an [audit
record](audit.md#providers-environments-catalogs-and-settings), with the owner
before and after.

The owner of an MCP server or A2A agent also decides which of its tools
[agents](agents.md#what-an-agent-may-call) may call beyond the read-only
default: `sekisho grants pending` shows what waits for a decision, and `approve` or
`refuse` decides them. Handing the entry to someone else hands them the
decisions; an admin may decide any. Deleting a source deletes its entries, and their grants with them.

### Quarantine

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/catalog/mcp-servers/team/github/quarantine \
  -d '{"reason": "CVE-2026-1234: leaks tokens"}'
```

`reason` has 1–500 characters, newlines allowed. Quarantining an entry
that is quarantined already, or lifting one that isn't, is 409. Lifting the quarantine of a server or
toolkit that would take a key's list of tools past 64 KiB is refused (422
on `quarantine`), and the entry stays quarantined. Every
period is kept in the entry's `quarantine_history`, and each quarantine and
each lifting is an [audit
record](audit.md#providers-environments-catalogs-and-settings) that says who
did it, why, and which version was in use. The record stays when the entry is
deleted; the history doesn't. Environments that
list a quarantined entry keep listing it, flagged in their
`catalog_status` and `delivered`, and new ones can't add it; a quarantined
toolkit brings nothing to any environment. Delivery documents
leave it out of `entries` and list it under `quarantined`, and its files
are no longer served, so the next `sekisho use` removes it from machines. At the gateway, a quarantined MCP
server is refused in every environment within 5 seconds, in running
sessions too.

## Toolkits

A toolkit is a reusable set of catalog entries, such as everything a
FinOps team uses, that environments will list as one item. It is itself
an entry of kind `toolkit`, written in Sekisho's format in a `catalog`
source:

```yaml
apiVersion: sekisho/v1alpha1
kind: Toolkit
name: finops
description: Cloud cost questions and reports.
mcp_servers:
  - aws-cost-explorer
  - server: github
    tools: [search_issues, get_issue]
a2a_agents: [cost-analyst]
skills: [finops-report]
plugins: [focus-export@platform-plugins]
prompts: [monthly-review]
instructions: [cost-tags]
```

It lists `mcp_servers`, `a2a_agents`, `skills`, `plugins`, `prompts` and
`instructions` (kept in their order), at least one entry in all. An MCP server is its name, or
`{server, tools}` to allow only those tools; without `tools` it allows
them all, and `tools: []` is refused. A toolkit holds catalog entries
only: `models` (models, default models, access and budgets belong to
environments) and `toolkits` (toolkits don't hold toolkits) are refused,
as is any other field, an entry listed twice, and a tool's name that is
empty or listed twice.

**References** are an entry's name, or `name@source`. **A bare name means
the entry of that kind and name in the toolkit's own source**, when it has
one, so a toolkit published in a repository works in any install, whatever
that install calls the source; `name@source` picks another source on
purpose. Only when its own source has no such entry is a bare name looked
up in the other sources, where it must be unique. (Environments don't get
this preference: their bare names must always be unique.)

Each reference is bound to an entry when a sync records a new version of
the toolkit, from any source, this sync's entries included. **A version
keeps its bindings**: a source added later with an entry of the same name
changes nothing until the toolkit itself changes. A version is refused
when a reference names no entry, names a name several other sources hold,
names an entry another reference names too, or names a quarantined entry
or one removed from its source (as an environment can't newly list one);
the report says which, such as
`skills[0]: pdf is in sources a, b: write pdf@a or pdf@b`. An entry its
source hasn't applied yet may be named: it is applied with its source.
As with any refused entry, environments keep the version they use.

A changed toolkit is a new version that waits for an [apply](#apply) of
its source, like any entry. One toolkit's answer gives, for its `applied`
and `pending` revisions, `members`:

```json
[{"kind": "mcp_server", "reference": "github", "source": "platform",
  "name": "github", "tools": ["search_issues", "get_issue"],
  "quarantined": false, "removed": false}]
```

Every entry's answer lists the `toolkits` whose applied version lists it.
A toolkit can be [quarantined](#quarantine) like any entry. A source can't
be deleted while a toolkit of another source lists one of its entries in
its applied or pending version (409 `in_use`, naming the toolkit, such as
`toolkits/platform/finops`); a source's own toolkits go with it.

## Registry credentials

Some registries want a password to resolve an image's tag.

| Route | Does |
|---|---|
| `GET /api/v1/registry-credentials` | Every host with a credential, and its username: `[{"host", "username"}]` |
| `PUT /api/v1/registry-credentials/{host}` | Set `{"username", "password"}` for `host` (`host[:port]`, such as `ghcr.io` or `registry.example.com:5000`), replacing any |
| `DELETE /api/v1/registry-credentials/{host}` | Remove it (204) |

Hosts are kept lowercase. Passwords are sealed in the database, sent only
to their registry, and never answered back. Docker Hub is
`registry-1.docker.io`.

## Package registries

Local MCP servers start on developers' machines through `npx`, `uvx` and
the like, which fetch packages from the public registries unless told
otherwise. An install can name its own, for every machine:

```bash
curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/package-registries \
  -d '{"npm": "https://npm.example.com/", "python": "https://pypi.example.com/simple"}'
```

`GET` and `PUT /api/v1/package-registries` are for admins. `PUT` replaces
both, and a field left out or `null` means the runner's default. Each is an
`https://` URL without a user name, password, query or fragment, since it
reaches every machine (422 otherwise, never quoting the value). Every
environment's delivery document carries them in `registries`, so a change
changes every environment's `revision`.

## Checking references

`POST /api/v1/check/references` says whether each catalog reference names
exactly one entry, for checks in CI. Anyone signed in, and any environment
key, may call it: entry names aren't secret, since every delivery document
carries them.

```json
{"references": [{"kind": "skill", "reference": "pdf"},
                {"kind": "mcp_server", "reference": "github@team"}]}
```

`kind` is `mcp_server`, `a2a_agent`, `skill`, `plugin`, `prompt`,
`instruction` or `toolkit` (400 otherwise); at most 1,000 references at once. The answer
keeps their order: `{kind, reference, source, name}` for a reference that
names one entry, else `{kind, reference, error}`: `no such entry`, a bare
name that several sources have (the error names them; write
`name@source`), or a reference that isn't one.

Before merging a change to a catalog repository, run
[`sekisho check`](cli.md#checking-a-catalog-or-environments-with-sekisho-check)
on it in CI: it makes the sync's checks without a server, and with
`--server` asks this endpoint about each toolkit's members.

## Importing Obot catalogs

`POST /api/v1/catalog-sources/import-obot` adds Obot catalog repositories
as `catalog` sources, each synced at once:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/catalog-sources/import-obot \
  -d '{"urls": ["https://github.com/obot-platform/mcp-catalog"]}'
```

It takes 1–50 `urls`, and an optional `username` and `token` for all of
them. The URLs are the forms Obot accepts:

| URL | Repository | Ref |
|---|---|---|
| `https://github.com/<org>/<repo>` (also `gitlab.com`, `bitbucket.org`) | `https://github.com/<org>/<repo>.git` | The default branch |
| `https://github.com/<org>/<repo>/<branch>` | The same | `<branch>` |
| `https://<host>/<path>/<repo>.git` | As given | The default branch |
| `https://<host>/<path>/<repo>.git/<branch>` | Up to `.git` | `<branch>` |

`https://` may be left out. Other hosts need the `.git` form. Without a
branch, Sekisho follows the repository's default branch, where Obot
assumes `main`. Every URL is checked before any source is added; a bad one
is 422 with its position, such as `urls[1]`. The answer (201) is
`{"sources": [...]}`. Each is named `obot-<repo>` (lowercase, other
characters as `-`), then `obot-<repo>-2`, `-3` and so on when the name is
taken.

### Virtual servers

An Obot virtual MCP server (a `type: vmcp` item) groups servers of the
catalog, each with the tools it enables. Sekisho has no virtual servers of
its own; it offers each one as an environment an admin can create. Each
sync's report lists them under `vmcps`, and
`GET /api/v1/catalog-sources/{name}/vmcps` lists the offers of the
source's applied sync:

| Field | What it is |
|---|---|
| `key`, `display_name`, `description` | The virtual server's `entryKey` (or its display name, made a name), name and description |
| `servers` | Each component's server, `{"server", "tools"}`; `tools` is the tools its `toolOverrides` enable, or `null` for all. A server two components name is listed once, with their tools together |
| `differences` | What can't carry over, one line each |
| `missing` | Servers an environment can't list, `{"server", "reason"}`: refused or not in the catalog, not applied yet, quarantined, removed, or with no tool enabled |

What carries over is each server and its enabled tools. What doesn't is
listed as a difference: components naming another catalog's entry
(`catalog::entry`, left out), tool prefixes, renamed tools and replaced
tool descriptions (tools keep their own names and descriptions),
configuration policies, single-user servers, tool search and profiles. A
virtual server with `minObotVersion` or `maxObotVersion` is refused, as in
Obot.

`POST /api/v1/catalog-sources/{name}/vmcps/{key}/environment` creates the
environment:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/catalog-sources/obot-mcp-catalog/vmcps/team-tools/environment \
  -d '{"name": "team-tools", "access_groups": ["github/acme:platform"], "models": ["claude-sonnet-4-5"]}'
```

It takes the environment's `name`, and optionally its `access_groups` and
`models`. The environment gets the virtual server's description and its
servers as `<server>@<source>` with their tools; missing servers are left
out. The answer (201) is `{"environment", "differences", "missing"}`, and
whoever creates it owns it. It never replaces an environment: a name
that is taken is 409, and the environment stays as it was. Change it
afterwards as any other [environment](environments-and-keys.md).
