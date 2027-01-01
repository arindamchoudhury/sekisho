# The `sekisho` CLI

Developers sign in to Sekisho with the same `sekisho` binary the server
runs. It signs in, keeps the session fresh and signs out, lists the
environments you may use, manages your environment keys, installs an
environment into the coding tools of a folder or of your own config, and
starts the tools that take their key from a run.

## Installing it

There are no release binaries yet. Build it from a clone with Rust 1.100.0:

```bash
cargo install --path crates/sekisho-server
```

### The tools tested end to end

The end-to-end tests install an environment with `sekisho use` and run
each tool once, non-interactively, against the gateway, at these
versions: Claude Code 2.1.325, Codex 0.169.0, Gemini CLI 0.68.0, OpenCode
1.19.5, GitHub Copilot CLI 1.0.112, Pi 1.5.2, Qwen Code 0.27.3 and Kilo
CLI 7.8.28 (with uv 0.13.8 and pipx 1.18.16 for local servers). Each calls
its default model on its own API's route, a request carries no Sekisho
token on to the provider, and the spend is charged to the key's owner or
the signed-in person. They also prove that an environment's instruction
reaches every tool's model requests beside a repository's own
`AGENTS.md`; that `npx` and `uvx` hold a local server's dependencies to
the entry's applied time; that a plugin packed by APM reaches Claude Code;
that a quarantined skill is removed by the next `use`; that a used-up
budget reaches each tool as Sekisho's message within seconds; and that a
`sekisho run` session outlives its access token. Each tool also signed in
to an environment's [MCP endpoint](mcp.md#what-the-eight-tools-do) with its
own flow, and reached it through `sekisho mcp` over SSH, with and without
a keyring. Codex's `--profile` was not run on Windows. Other versions may
behave differently.

## Signing in

```bash
sekisho login https://sekisho.example.com
```

`login` opens your browser at Sekisho's sign-in page and waits up to 10
minutes. After you sign in, the browser comes back to a port on
`127.0.0.1` that `login` is listening on, and the page says you can close
the tab. Without a URL, `login` uses the server already set, or
`SEKISHO_URL`.

| Option | What it does |
|---|---|
| `--no-browser` | Prints the sign-in link on stderr and doesn't open a browser. The browser must still be on this machine, since it comes back to `127.0.0.1` |
| `--device` | For a machine without a browser, such as one you reach over SSH: prints a code and a link, which you open on any device to sign in. `login` checks every 5 seconds (longer when Sekisho asks it to slow down) until you approve, for up to 10 minutes |

The browser sign-in is OAuth's authorization code flow with PKCE; `login`
refuses an answer that doesn't carry the sign-in's own `state`, that names
another server as its issuer, or that names none although the server says it
always does (RFC 9207), and keeps waiting. Both flows sign in as the
client `sekisho-cli` ([People and sign-in](people-and-sign-in.md)).

`login` keeps the server's URL and your email in `config.json`, and the
tokens in the operating system's credential store (below). It is signed in
to one server at a time: signing in to another ends the session on the
first and forgets its tokens.

The server URL must start with `https://`, or with `http://` only for this
computer (`127.0.0.1`, `[::1]` or `localhost`). It can't hold a user name,
password, query or fragment. The CLI never follows a redirect: if Sekisho
answers with one, the command fails and names the status, so check the URL.

## Where tokens are kept

Tokens never go in a file. `login` keeps the session's access token, its
expiry and its refresh token together as one entry in the credential store,
service `sekisho`, account the server's URL:

| System | Store | Who can read the entry |
|---|---|---|
| macOS | The login Keychain | Programs you allow; the Keychain asks |
| Windows | Credential Manager, as the generic credential `sekisho:<server URL>`. It is kept on this machine (*Local machine persistence*), so it never roams with your profile to other machines | Any program running as you |
| Linux with a desktop | Secret Service (GNOME Keyring, KWallet) | Any program running as you |
| Linux without Secret Service | The kernel's keyutils: your session keyring, and your persistent keyring where the kernel has one. It is kept in memory only, so a reboot loses it and you sign in again | Any program running as you |

On Windows, `cmdkey /list` shows the entry.

Some sessions have no credential store at all: Windows reached over SSH
with a key, or a Windows service or scheduled task that doesn't store your
password (Credential Manager needs your password to open), or a Linux
machine with neither Secret Service nor keyutils. There `login` says so
and stops before signing in, since it couldn't keep the session. Use
`SEKISHO_URL` with `SEKISHO_KEY` instead: [an agent's key](#agents) for a job
or a service, or [a key of your own](#environment-keys) for your own work there.

WSL runs the Linux build, so a WSL distribution keeps its own sign-in, in
Secret Service or keyutils, apart from Windows' Credential Manager. Sign in
in each.

If the store refuses to save after you have signed in, `login` warns that
the sign-in isn't kept.

## Fresh tokens

```bash
sekisho token
```

prints a token and a newline on stdout, and nothing else, so a coding tool
can run it for its key. The access token is reused until 5 minutes before
it expires (it lasts an hour, or until the session ends if that is sooner);
then `token` refreshes it. Refresh tokens work once, and a used one that
comes back ends the session, so a refresh runs under a lock file that other
`sekisho` processes wait for: `refresh.lock` in `~/.cache/sekisho`, or
`%LOCALAPPDATA%\sekisho` on Windows, which never roams. When the session has
ended (signed out, revoked, or its time is up:
[7 days after signing in](people-and-sign-in.md#how-long-a-session-lasts),
unless your admin set another limit), `token` forgets it and exits with 4.
Inside [`sekisho run`](#starting-a-tool-with-sekisho-run), `token` asks the
run's proxy instead.

### Working as an agent: `sekisho token --as`

```bash
sekisho token --as report-bot --env pay
```

prints a token for working as an [agent](agents.md#acting-as-an-agent) you
hold Run on, with the same one-line output. It works for that agent in that
environment alone, for up to an hour and never past your session, and the
agent's rules apply to what it does, not yours. Without `--env` it means the
only environment installed here (this folder's install, else your global
one), or the one every tool takes its models from; with none or several, it
asks for `--env` (exit 2). The token is made from your signed-in session, so
an environment key (`SEKISHO_KEY`) can't ask for one (exit 4: not signed in),
nor can a token that is already an agent's (exit 2). `sekisho run --as` with
`SEKISHO_KEY` is exit 2. A refusal is one answer for every cause: you
don't hold Run on the agent, you or the agent may not use the environment, the
agent is disabled, or there is no such agent (exit 3, with the server's
words); a session that has ended is exit 4.

## Signing out

```bash
sekisho logout
```

ends the session at Sekisho and forgets its tokens. They are forgotten even
when Sekisho can't be reached; then `logout` warns that Sekisho didn't
confirm the end, and the session lasts until its time is up.

## Your environments

```bash
sekisho env list
```

lists the environments you may use, with their models and descriptions:

```text
  NAME  MODELS                    MODELS FOR          DESCRIPTION
  ops
* pay   claude-sonnet-4-5, gpt-5  claude-code, codex  Payments team
```

A `*` marks an environment installed in the current folder (from its
`.sekisho/lock.json`, which [`sekisho use`](#installing-an-environment) writes), and `MODELS FOR`
names the coding tools in this folder that take their models from it. A
lock file that isn't Sekisho's stops the command with an error naming it.

`--json` prints a list of `{name, description, notice, models, installed,
model_tools}`.

## Installing an environment

```bash
sekisho use pay
```

writes the environment `pay` into the coding tools of the current folder:
its models, local MCP servers, skills, plugins, prompts and
[instructions](#instructions), for all eight tools of release 1: Claude
Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Pi, Qwen Code and
Kilo CLI.

| Option | What it does |
|---|---|
| `--target <tool>,…` | The tools to install for (`claude-code`, `codex`, `gemini-cli`, `opencode`, `copilot-cli`, `pi`, `qwen-code`, `kilo-cli`). Without it, the tools found here: a tool's folder in the project (`.claude/`, `.codex/`, `.gemini/`, `.opencode/`, `.pi/`, `.qwen/`, `.kilo/`), or its program on `PATH` (`claude`, `codex`, `gemini`, `opencode`, `copilot`, `pi`, `qwen`, `kilo`). None found is an error listing the targets |
| `--global` | Your own config instead, for every folder: `~/.claude` (or `$CLAUDE_CONFIG_DIR`), `~/.codex` (or `$CODEX_HOME`), `~/.gemini` (or `.gemini` in `$GEMINI_CLI_HOME`), `~/.config/opencode` and `~/.config/kilo` (in `$XDG_CONFIG_HOME` when set), `~/.copilot` (or `$COPILOT_HOME`), `~/.pi/agent` (or `$PI_CODING_AGENT_DIR`), `~/.qwen` (or `$QWEN_HOME`); skills for Codex, OpenCode, Copilot CLI, Pi and Kilo CLI in `~/.agents/skills` |
| `--dir <path>` | The project folder, instead of the current one |
| `--models` | Make this environment the one these tools take their models from |
| `--mcp-sign-in auto\|tool\|cli` | How the tools sign in to the environment's [MCP endpoint](#the-mcp-endpoint): `auto` (the default) uses the bridge `sekisho mcp` over SSH and with `SEKISHO_KEY`, each tool's own browser sign-in otherwise |
| `--dry-run` | Show what would change, with each update's diff, and write nothing |
| `--yes` | Overwrite your own files and settings that are in the way, without asking |
| `--force` | Replace or remove files and settings you edited since Sekisho wrote them |

It works signed in, or with an [environment key](#environment-keys) in
`SEKISHO_KEY`: a CI job can install the environment its key is for.

Every file is checked before anything is written: its SHA-256 against
what the server sent, its size, hidden Unicode characters (a dangerous
one stops the install; others are listed as warnings, but any invisible
character in an instruction stops it), and its path,
which can't leave its folder or pass through a symbolic link. Each file is
written whole and at once; if a later write fails, everything already
written is put back, and the lock file is unchanged.

`use` prints what it changed, one line each:

```text
+ claude-code: .claude/skills/pdf/SKILL.md
~ claude-code: .claude/settings.local.json model
- claude-code: .claude/commands/old-review.md
! claude-code: .claude/skills/deploy/SKILL.md
Claude Code takes its models from "pay".
```

`+` added, `~` updated, `-` removed (the environment no longer delivers
it, or it is quarantined), `!` kept: you edited it since Sekisho wrote
it, so it is left as you made it (`--force` replaces it). A setting in a
shared file is named by its key, such as
`.mcp.json mcpServers.fetch`. Running `use` again brings the folder up
to the environment's current version.

### Your own files

Sekisho never overwrites a file, or a setting in a shared config file,
that it didn't write and that holds something else: `use` lists them and
asks on the terminal, and without a terminal it stops with exit 3 (run
again with `--yes` to overwrite them). The same content already in place
is taken over quietly. Settings files are changed key by key, so your
other keys, comments and order are kept, and `uninstall` takes out only
Sekisho's keys.

### The lock file

`.sekisho/lock.json` in the project (or `global/lock.json` in Sekisho's
config folder for `--global`) records each installed environment, which
tool takes its models from which, and every file and setting Sekisho
wrote, with a SHA-256 of what it wrote. It holds no token or key. In a
Git repository, `.sekisho/` and the files Sekisho wrote are listed in a
marked block of `.git/info/exclude`, never `.gitignore`; `uninstall`
removes the block. In a worktree the block goes in the repository's
shared `info/exclude`, marked with the worktree's name. A file already
tracked by Git, such as a committed `.mcp.json`, still shows Sekisho's
change as a change.

Never commit `.sekisho/`. Each lock is signed with a key kept in
Sekisho's config folder (`lock.key`), and a lock this machine didn't
write, such as one a repository carries or a folder copied from another
computer, is never acted on: `uninstall`, `status` and `sekisho run`
refuse it (exit 3), and `use` starts afresh, warning that it did and
asking about any file in its way that differs from what it would write.
Remove such a lock and run `use` again.

Some files and settings of a project install live in a tool's home or
yours, such as Codex's profile and Kilo CLI's providers, and every
project with the same environment shares them. Sekisho keeps a list of
its installs on this machine (`scopes.json` in its config folder), and
`uninstall` leaves such a file or setting while another install still
uses it.

### When a tool's folder moves

Each tool has a variable that moves its own folder:

| Tool | Variable |
|---|---|
| Claude Code | `CLAUDE_CONFIG_DIR` |
| Codex | `CODEX_HOME` |
| Gemini CLI | `GEMINI_CLI_HOME` (its folder is `.gemini` in it) |
| OpenCode, Kilo CLI | `XDG_CONFIG_HOME` (their folders are `opencode` and `kilo` in it) |
| GitHub Copilot CLI | `COPILOT_HOME` |
| Pi | `PI_CODING_AGENT_DIR` |
| Qwen Code | `QWEN_HOME` |

Sekisho follows these, so set them the same way for `sekisho` as for the
tool. A relative folder is ignored, and the default one used: the tool
would take it from wherever it starts.

When an install writes to a tool's own folder, the lock file records
which folder that was. A global install does, and so do some project
installs, such as one with Codex's profile. If the tool's folder is a
different one later:

- `use` for that tool changes nothing and stops (exit 3). It names both
  folders and the commands to run:
  `sekisho uninstall --target <tool>` (with `--global` for a global
  install), then `sekisho use` again for each environment. Or set the
  variable back;
- `uninstall` cleans up the folder that was installed in, whatever the
  variable says now, and runs `claude plugin` with that folder;
- `status` checks the files where they were installed, and says that the
  folder moved;
- `sekisho run` refuses to start the tool (exit 3): without Sekisho's
  settings it might call its own provider directly, as Codex does.

Other tools aren't affected. Another spelling of the same folder, or a
link to it, isn't a move. One install can't be in two folders of the same
tool at once.

Older versions of `sekisho` didn't follow these variables and always
wrote to the default folders, so a tool with no folder in its lock was
installed in its default one. They did run `claude plugin` with your
`CLAUDE_CONFIG_DIR`, so when the lock doesn't say where Claude Code's
folder was, `uninstall` runs it with your current one: set it as it was
when you installed.

A Claude Code project install keeps its files in the project, so it isn't
stopped, but Claude Code registers its plugins in its own folder. After
`CLAUDE_CONFIG_DIR` changes, `use` registers them in the new folder. The
old one keeps its registration, so before you change the variable, run
`sekisho uninstall --target claude-code` in each project with plugins.

### Several environments in one folder

Environments add up: `sekisho use ops` where `pay` is installed adds
`ops`'s skills, servers, plugins, prompts and instructions and keeps `pay`'s. Each tool
takes its models from one of them: the first installed, until
`sekisho use <env> --models` moves them. The same catalog entry in two
environments is written once and stays until neither delivers it; a newer
version of it, from either, is written for both. A name two environments
deliver with different content, such as two prompts called `deploy` from
different sources, stops the `use` before anything is written (exit 3,
naming the other environment): ask an admin to rename one, or uninstall
the other. So does an instruction name two environments deliver from
different sources with different text, though each environment's
instruction files carry its name. Skills and local MCP servers can't
clash this way, since their names are
[unique across the install](catalogs.md#names).

### Instructions

An environment's [instructions](catalogs.md#instructions) become files of
Sekisho's own that each tool loads in every session, one per instruction
(below for each tool). Each starts with a heading saying where it comes
from, its text's own first heading (or its name) then the environment and
the instruction:

```markdown
# Payments style (Sekisho environment pay, instruction style)

Short functions. Money is integer micro-USD.
```

A plugin's APM instructions (`instructions/*.instructions.md`) are
written the same way, as `<plugin>-<name>`, with `plugin <plugin>` in the
heading. One whose `applyTo` is `**`, or that has none, loads in every
session; any other `applyTo` makes it apply only to those files, which
Claude Code and Qwen Code support (as `paths:`) and Copilot CLI (as
`applyTo`), and Codex, Gemini CLI, OpenCode, Pi and Kilo CLI don't, so it
is skipped there with a warning.

**Sekisho never writes a repository's or your own instructions file**:
`AGENTS.md`, `CLAUDE.md`, `.claude/CLAUDE.md`, `AGENTS.override.md` or
`.github/copilot-instructions.md` in a project, nor `AGENTS.md`,
`CLAUDE.md`, `AGENTS.override.md` or `copilot-instructions.md` in a
tool's own folder. Those belong
to the repository or to you, and writing one would change what the tool
reads: in Claude Code, a `CLAUDE.md` stops it reading the repository's
`AGENTS.md`. A plugin's top-level `AGENTS.md` is skipped with a warning.

When the environments installed for a tool together load more than
16 KiB of instructions in every session, `use` warns: every session pays
for them, and one environment may deliver at most that much.

### Beside a global install

A project install and a `--global` one both stay, and each tool combines
them its own way. `use` says what a session in the folder also gets from
a global environment that the folder doesn't hold, and, for a name both
define, whose copy runs. Claude Code uses the folder's model settings,
loads MCP servers, skills, prompts and plugins from both, and on a shared
name runs the folder's MCP server but the global skill or prompt (a
personal skill beats a project one):

```text
Claude Code also loads the global environment "tools": skill "deploy" (the session uses "tools"'s), MCP server "db".
```

Gemini CLI and Qwen Code use the folder's model settings too, and on a
shared name run the folder's MCP server and skill. A prompt both define
is kept twice, one of them renamed with a prefix. Codex takes the
folder's profile only when it is chosen (`codex --profile` or `sekisho
run codex`), so a project's and a global install's models never meet;
it loads MCP servers from both, the folder's winning a shared name, and
lists both scopes' skills; the folder's `developer_instructions` replace
the global ones. Copilot CLI loads MCP servers, skills and instructions
from both, the folder's first. OpenCode and Kilo CLI merge the global
and the project config, the folder's winning a key both set, and load
both scopes' `instructions` entries. Pi loads MCP servers, skills and
prompts from both, the folder's first, but the folder's
`APPEND_SYSTEM.md` replaces the global one.

### The MCP endpoint

When the environment has a remote MCP server or an A2A agent, `use` gives
each tool the environment's [MCP endpoint](mcp.md) as one MCP server,
`sekisho-<env>`. The remote servers come through it, so none is written
on its own; a plugin's own servers are separate, as before. When the
environment's last remote server and agent go, the next `use` removes the
entry.

How the tools sign in to it, chosen by `--mcp-sign-in`:

| `--mcp-sign-in` | What the tools get |
|---|---|
| `tool` | The endpoint's URL. Each tool signs in itself, in a browser, the first time it uses it |
| `cli` | A local server, the bridge [`sekisho mcp`](#the-mcp-endpoint-over-ssh-and-in-ci-sekisho-mcp), which signs in as the CLI does: no browser on this machine needed |
| `auto` (the default) | `cli` with `SEKISHO_KEY` set, or in an SSH session (`SSH_CONNECTION` or `SSH_TTY` set); otherwise `tool` |

The [lock file](#the-lock-file) keeps the choice for each environment, so
a folder used both over SSH and at the desk doesn't switch back and
forth: later installs keep it until `--mcp-sign-in` is given. With
`SEKISHO_KEY`, an install always uses `cli`, and that isn't kept; a lock
from before this has no choice, so `auto` decides. `use` says which it
chose and why, then names each server that signs you in and that you
haven't [connected](#your-accounts-at-mcp-servers-sekisho-connections)
yet. It never waits for that, and with `SEKISHO_KEY` it says nothing
about connections:

```text
Tools sign in to pay's MCP endpoint through `sekisho mcp`, since this is an SSH session.
MCP server "issues" in pay isn't connected: run `sekisho connections connect pay issues`.
```

Where each tool's entry goes, in a project and with `--global`, and what
it holds. With their own sign-in, a tool gets the
[client Sekisho registered for it](mcp.md#pre-registered) and the header
`x-sekisho-tool` with its name, which tells the gateway
[which tool made a call](gateway.md#which-coding-tool-made-a-call):

| Tool | File and key | `tool` | `cli` |
|---|---|---|---|
| Claude Code | `.mcp.json` `mcpServers`; `~/.claude.json` `mcpServers` | a project: `{"type": "http", "url"}` (see below); global: also `headers` and `oauth.clientId` | `sekisho mcp <env> --tool claude-code`; a project: see below |
| Codex | `.codex/config.toml`; `~/.codex/config.toml`: `[mcp_servers.sekisho-<env>]` | `url`, `http_headers`; no client ID: Codex registers itself | `env_vars` names the bridge's variables |
| Gemini CLI | `.gemini/settings.json`; `~/.gemini/settings.json`: `mcpServers` | `url`, `type: "http"`, `headers`, `oauth.enabled` and `oauth.clientId` | the bridge's variables in `security.environmentVariableRedaction.allowed` |
| Qwen Code | `.qwen/settings.json`; `~/.qwen/settings.json`: `mcpServers` | `httpUrl`, `headers`, `oauth.enabled` and `oauth.clientId` | the command |
| OpenCode | `.opencode/opencode.json`; `~/.config/opencode/opencode.json`: `mcp` | `type: "remote"`, `url`, `enabled`, `headers`, `oauth.clientId` | `type: "local"` and the command |
| Kilo CLI | `.kilo/kilo.json`; `~/.config/kilo/kilo.json`: `mcp` | as OpenCode | as OpenCode |
| Copilot CLI | `.mcp.json` `mcpServers`; `~/.copilot/mcp-config.json` `mcpServers` | a project: as Claude Code's; global: `type: "http"`, `url`, `headers`, `oauthClientId`, `oauthPublicClient` | `env` with `${NAME}` for each of the bridge's variables set as `use` ran; a project: see below |
| Pi | `.pi/mcp.json`; `~/.pi/agent/mcp.json`: `mcpServers` | `url`, `type: "http"`, `headers`, `oauth.clientId` | the command |

The bridge's variables are `SEKISHO_URL`, `SEKISHO_KEY`,
`SEKISHO_RUN_URL`, `SEKISHO_RUN_KEY`, `SEKISHO_CONFIG_DIR`,
`SEKISHO_MCP_LOG` and, on Linux, `DBUS_SESSION_BUS_ADDRESS` and
`XDG_RUNTIME_DIR`, which the credential store needs. Each is passed by
name, never by value: no file, lock or output holds a key, a token or a
run's secret. Claude Code, Qwen Code, OpenCode, Kilo CLI and Pi hand their
servers their whole environment, so nothing is written for them. Codex
and Gemini CLI hand on only the names they are given, and skip one that
isn't set. Gemini CLI hides any variable whose name holds `KEY` from its
MCP servers, and in GitHub Actions every variable not allowed.

Limits:

- A project's `.mcp.json` is read by both Claude Code and Copilot CLI, so
  its entry is the same from either and names neither tool: with their
  own sign-in, no client ID or header, so each tool registers itself
  ([a client ID metadata document](mcp.md#a-client-id-metadata-document)),
  and the gateway can't tell which of the two made an MCP call; through
  the bridge, `sekisho mcp <env>` without `--tool`, and `env` with
  `${NAME}` for each of the bridge's variables set as `use` ran.
- Copilot CLI hands its servers only a few variables of its own, so the
  bridge gets only those set when `use` ran. Run `use` again after
  setting another, such as `SEKISHO_KEY`. `sekisho run`'s variables are
  set only once a run starts, so under Copilot CLI the bridge uses your
  stored sign-in rather than the run's.
- Claude Code keeps a `${NAME}` whose variable isn't set as it is, and
  warns: in a project, a variable set when `use` ran and unset later
  reaches the bridge as that text. Run `use` again.
- Claude Code with `CLAUDE_CODE_MCP_ALLOWLIST_ENV` set hands its servers
  only the variables on its own list.
- Gemini CLI's allowed list is also what its shell tool may see when
  `security.environmentVariableRedaction.enabled` is on, or in GitHub
  Actions.

### What Claude Code gets

| What | In a project | With `--global` |
|---|---|---|
| Model settings | `.claude/settings.local.json` | `settings.json` in `~/.claude` or `$CLAUDE_CONFIG_DIR` |
| Local MCP servers | `.mcp.json`, approved in `enabledMcpjsonServers` | `mcpServers` in `.claude.json` (`~/.claude.json`, or in `$CLAUDE_CONFIG_DIR`) |
| Skills | `.claude/skills/<name>/` | `skills/<name>/` |
| Prompts | `.claude/commands/<name>.md` | `commands/<name>.md` |
| Plugins | a marketplace `sekisho-<env>-<hash>` in `.sekisho/claude-plugins/<env>/` | a marketplace `sekisho-<env>` in Sekisho's config folder |
| Instructions | `.claude/rules/sekisho-<env>-<name>.md` | `rules/sekisho-<env>-<name>.md` |

The model settings, written only by the folder's model environment and
only when the environment has a model the Anthropic API reaches (else a
warning says so):

| Setting | Value |
|---|---|
| `apiKeyHelper` | `sekisho token`, so Claude Code asks for a fresh token itself; `sekisho`'s full path when it isn't on `PATH` |
| `model` | the environment's `anthropic` [default model](environments-and-keys.md#default-models) |
| `env.ANTHROPIC_BASE_URL` | `<gateway>/env/<name>/anthropic` |
| `env.ANTHROPIC_DEFAULT_OPUS_MODEL`, `env.ANTHROPIC_DEFAULT_SONNET_MODEL`, `env.CLAUDE_CODE_SUBAGENT_MODEL` | the default model |
| `env.ANTHROPIC_DEFAULT_HAIKU_MODEL` | the small model, else the default |
| `env.CLAUDE_CODE_API_KEY_HELPER_TTL_MS` | `3000000`: a token is asked for again after 50 minutes |
| `env.ANTHROPIC_CUSTOM_HEADERS` | a line `x-sekisho-tool: claude-code`, beside any lines of yours |

A local MCP server's settings from your own environment are written as
references, `${GITHUB_TOKEN}` (or `${LOG_LEVEL:-}` for one it can do
without), never as values. Plugins are turned on in `enabledPlugins` as
`<plugin>@sekisho-<env>-<hash>`, from the marketplace declared in
`extraKnownMarketplaces`. Claude Code 2.1.325 loads that marketplace and
its plugins only once its own `claude plugin` command adds and installs
them, so `use` runs it after writing the files, and prints each command:

```text
Ran `claude plugin marketplace add /work/app/.sekisho/claude-plugins/pay --scope local`.
Ran `claude plugin install fmt@sekisho-pay-1f3a9c2e --scope local`.
```

Claude Code keeps known marketplaces by name for all your folders, so a
project's is named for that project: `<hash>` is 8 hex characters of
the SHA-256 of the folder's full path. The commands run in the project
folder. (`--scope user` for a `--global` install, whose marketplace is
`sekisho-<env>`.) Both are harmless to run
again, and the plugins load in place, so a later `use` that updates them
needs nothing more. `uninstall`, and a `use` after which the environment
no longer delivers a plugin, run `claude plugin uninstall` and `claude
plugin marketplace remove`. When `claude` isn't on your `PATH`, `use`
prints the commands for you to run instead; one that fails, or doesn't
finish within 60 seconds and is stopped, is a warning
naming it.

`.claude/settings.local.json` is yours alone and applied over the
committed `.claude/settings.json`, so in your sessions Sekisho's settings
win. A teammate who hasn't run `sekisho use` gets the committed file's
`model`, `env` and `apiKeyHelper`, if it sets them.

`ANTHROPIC_CUSTOM_HEADERS` holds `Name: Value` lines, and Sekisho owns
only its own line, [`x-sekisho-tool`](gateway.md#which-coding-tool-made-a-call):
lines of yours in the same file stay, through `use` and `uninstall`. A
line of yours naming `x-sekisho-tool` is asked about first. Claude Code
takes the whole variable from the settings file that wins, so when the
committed `.claude/settings.json` sets it too, `use` warns that its lines
aren't sent in your sessions; copy them into
`.claude/settings.local.json` to keep them.

Instructions are rules: Claude Code loads `.claude/rules/` at launch with
the priority of `.claude/CLAUDE.md`, and rules don't count as a
`CLAUDE.md`, so the repository's `AGENTS.md` still loads beside them. A
plugin's instructions are written there too, since Claude Code loads no
instructions from inside a plugin; a path-scoped one gets `paths:`.

### What Gemini CLI gets

| What | In a project | With `--global` |
|---|---|---|
| Model settings, MCP servers | `.gemini/settings.json` | `settings.json` in `~/.gemini` (or `.gemini` in `$GEMINI_CLI_HOME`) |
| Skills | `.gemini/skills/<name>/` | `skills/<name>/` |
| Prompts | `.gemini/commands/<name>.toml` | `commands/<name>.toml` |
| Instructions | `.gemini/sekisho/<env>/<name>.md`, imported by `GEMINI.md` | an extension `extensions/sekisho-<env>/` |

The model settings, when the environment has a model the Gemini API
reaches: `model.name`, the `gemini` [default model](environments-and-keys.md#default-models),
and `security.auth.selectedType` `gemini-api-key`. Start Gemini CLI with
[`sekisho run gemini-cli`](#starting-a-tool-with-sekisho-run), which gives
it `GOOGLE_GEMINI_BASE_URL` and `GEMINI_API_KEY`. (Gemini CLI's own
`gateway` auth type is refused by its terminal interface, so the API-key
type, which reads the same base URL, is used.)

Gemini CLI reads a folder's `.gemini/` (settings, skills, commands and
local MCP servers) only once you trust the folder: accept its prompt, or
use `/permissions`. Until then, your own `~/.gemini/settings.json` applies,
and `gemini -p` in such a folder refuses to start ("Invalid auth method
selected"), since the base URL alone makes it choose its `gateway` type.

Each prompt becomes a TOML command, with its frontmatter's `description`
and `$ARGUMENTS` written as `{{args}}`. A prompt whose text has `!{…}` or
`@{…}` is skipped with a warning: Gemini CLI would run the first as a
shell command and read the second as a file to inject.

A local MCP server's settings from your environment are written as
`${GITHUB_TOKEN}` references: Gemini CLI hands its servers only a cleaned
copy of its environment, without names like `*TOKEN*` or `*KEY*`, so every
one is named, and one you haven't set reaches the server empty.

Gemini CLI reads instructions only from its context files, `GEMINI.md`
by default, so in a project each instruction is a file under
`.gemini/sekisho/<env>/` and `GEMINI.md` gets one block importing them:

```markdown
<!-- sekisho:start: managed by `sekisho use`; edits are overwritten -->
@./.gemini/sekisho/pay/style.md
<!-- sekisho:end -->
```

A `GEMINI.md` that doesn't exist is created, and excluded from Git like
Sekisho's other files. One you wrote is asked about before the block is
added at its end ([Your own files](#your-own-files)), and only the block
is ever changed; the last `uninstall` takes the block out, and the file
too if Sekisho made it and nothing else is left. If your
`context.fileName` setting reads other files and not `GEMINI.md`, the
instructions are skipped with a warning: Sekisho never writes those
files. With `--global`, each environment gets an extension of its own,
`~/.gemini/extensions/sekisho-<env>/`, whose `SEKISHO.md` holds its
instructions; Gemini CLI ignores it if your `security.allowedExtensions`
setting is set.

Gemini CLI has no project folder for extensions and doesn't read Claude
Code plugins, so a plugin is taken apart: its skills go to `skills/`, its
commands to `commands/<plugin>/` (`/<plugin>:<command>`), and its MCP
servers to `mcpServers` as `<plugin>-<server>`. A server run through a
package runner gets the same publish-time cutoff and registries as a
catalog server; one that runs a file of the plugin's runs it from a copy
of the plugin in `.sekisho/plugins/<env>/<plugin>/` (or Sekisho's config
folder for `--global`). Its hooks, agents and container servers are
skipped, with a warning.

### What Qwen Code gets

| What | In a project | With `--global` |
|---|---|---|
| Model settings, MCP servers | `.qwen/settings.json` | `settings.json` in `~/.qwen` (or `$QWEN_HOME`) |
| Skills | `.qwen/skills/<name>/` | `skills/<name>/` |
| Prompts | `.qwen/commands/<name>.toml` | `commands/<name>.toml` |
| Instructions | `.qwen/rules/sekisho-<env>-<name>.md` | `rules/sekisho-<env>-<name>.md` |

Qwen Code takes one provider for a session: the Anthropic Messages API
when the environment has an `anthropic` default model, else Chat
Completions with its `openai` default. The model settings:

| Setting | Value |
|---|---|
| `modelProviders.anthropic` (or `.openai`) | every model of the environment that API reaches, each with `baseUrl` `${SEKISHO_RUN_URL}/env/<name>/anthropic` (or `…/openai/v1`, with `wireApi` `chat-completions`) and `envKey` `SEKISHO_RUN_KEY` |
| `security.auth.selectedType` | `anthropic` (or `openai`) |
| `model.name` | the default model |

Each provider also gets `generationConfig.customHeaders` with
[`x-sekisho-tool: qwen-code`](gateway.md#which-coding-tool-made-a-call).

Qwen Code fills in `${SEKISHO_RUN_URL}` from its environment when it reads
its settings, so these settings work only inside
[`sekisho run qwen-code`](#starting-a-tool-with-sekisho-run). Prompts and
plugins are written as for Gemini CLI. Qwen Code's MCP servers inherit
its environment, so a server's setting with the same name as your
variable isn't written at all.

Instructions are rules, which Qwen Code loads at session start (a
plugin's path-scoped ones, with `paths:`, when a matching file is
touched). It reads a project's `.qwen/rules/` only at the root of its Git
repository, and only in a trusted folder when you have turned folder
trust on: `use` says so when the folder is inside a repository but not at
its root.

### What Codex gets

| What | In a project | With `--global` |
|---|---|---|
| Model settings | the profile `sekisho-<env>`, `~/.codex/sekisho-<env>.config.toml` | the same keys in `~/.codex/config.toml`, and the profile |
| Local MCP servers | `[mcp_servers.<name>]` in `.codex/config.toml` | the same in `~/.codex/config.toml` |
| Skills | `.agents/skills/<name>/` | `~/.agents/skills/<name>/` |
| Instructions | `developer_instructions` in `.codex/config.toml` | the same in `~/.codex/config.toml` |

(`~/.codex` is `$CODEX_HOME` when that is set.) Codex ignores a model
provider in a project's `.codex/config.toml`, so a project's model
settings are a profile in Codex's own folder:

```toml
model = "gpt-5"
model_provider = "sekisho-pay"

[model_providers.sekisho-pay]
name = "Sekisho pay"
base_url = "https://gateway.example.com/env/pay/openai/v1"
wire_api = "responses"

[model_providers.sekisho-pay.http_headers]
x-sekisho-tool = "codex"

[model_providers.sekisho-pay.auth]
command = "sekisho"
args = ["token"]
refresh_interval_ms = 300000
timeout_ms = 15000
```

Start Codex with `codex --profile sekisho-pay`, or `sekisho run codex`,
which does the same. Codex runs `sekisho token` for its key every five
minutes, and sends
[`x-sekisho-tool: codex`](gateway.md#which-coding-tool-made-a-call). The
model is the environment's `openai` [default model](environments-and-keys.md#default-models),
which the Responses API must reach, Codex's only API; without one Codex
gets no model settings. After `--global`, plain `codex` uses Sekisho too.
The profile is one file in Codex's folder for every folder that installs
the environment, so `uninstall` in one folder removes it for the others
until their next `sekisho use`.

Codex hands its MCP servers only a few variables of its own, so a server
setting from your environment is forwarded by name in `env_vars`, never
written as a value. Codex has no custom prompts, so prompts are skipped,
and a plugin works in Codex only once Codex installs it into its own
cache, so plugins are taken apart as for [Gemini CLI](#what-gemini-cli-gets):
their skills and MCP servers, without hooks, agents or commands.

`developer_instructions` is one value per scope, which Codex sends as a
developer message, so each environment's instructions are a section of
it of their own:

```toml
developer_instructions = """
<!-- sekisho:pay -->
# Payments style (Sekisho environment pay, instruction style)

Short functions. Money is integer micro-USD.
<!-- /sekisho:pay -->"""
```

A value you wrote yourself is asked about before a section is added
([Your own files](#your-own-files)); your text stays, and `uninstall`
takes out only Sekisho's section. Codex loads no instructions for some
files only, so a plugin's path-scoped one is skipped with a warning.

Codex reads a project's `.codex/config.toml` only once you trust the
folder, so `use` says so until `~/.codex/config.toml` records it as
trusted; Sekisho never trusts a folder for you. `codex exec` doesn't ask:
give it `--trust`.

### What Copilot CLI gets

| What | In a project | With `--global` |
|---|---|---|
| Model settings | none: through [`sekisho run copilot-cli`](#starting-a-tool-with-sekisho-run) | the same |
| Local MCP servers | `.mcp.json`, shared with Claude Code | `~/.copilot/mcp-config.json` |
| Skills | `.agents/skills/<name>/` | `~/.agents/skills/<name>/` |
| Instructions | `.github/instructions/sekisho-<env>-<name>.instructions.md` | `~/.copilot/instructions/sekisho-<env>-<name>.instructions.md` |

(`~/.copilot` is `$COPILOT_HOME` when that is set.) Copilot CLI takes a
custom model provider from its environment variables, so it starts
through `sekisho run copilot-cli` (by Copilot CLI's changelog, a custom
provider works signed out of GitHub). Its
own key command would start a program before every model request, so
the run's proxy holds the token instead.

Copilot CLI reads a project's `.mcp.json` as Claude Code does, so the
two share its entries, written once in Claude Code's form, with your
settings as `${NAME}` references; uninstalling one tool keeps what the
other still uses. A plugin's servers, taken apart for Copilot CLI as
`<plugin>-<server>`, are in that file too, so Claude Code, which runs the
plugin itself, asks whether to start them as well. Copilot CLI reads the
servers of a folder you trust. It reads no prompt files, so prompts are
skipped; plugins are taken apart as for Codex.

Each instruction is a file of its own for every path, which Copilot CLI
combines with the repository's:

```markdown
---
applyTo: "**"
---
# Payments style (Sekisho environment pay, instruction style)

Short functions. Money is integer micro-USD.
```

A plugin's path-scoped instruction keeps its own `applyTo` globs.

### What OpenCode gets

| What | In a project | With `--global` |
|---|---|---|
| Model settings | `.opencode/opencode.json` | `~/.config/opencode/opencode.json` |
| Local MCP servers | `mcp` in the same file | the same |
| Skills | `.agents/skills/<name>/` | `~/.agents/skills/<name>/` |
| Prompts | `.opencode/commands/<name>.md` | `~/.config/opencode/commands/<name>.md` |
| Instructions | `.opencode/sekisho/<env>/<name>.md`, each named in `instructions` | `~/.config/opencode/sekisho/<env>/<name>.md` |

A project's `.opencode/opencode.json` overrides the repository's own
`opencode.json`, so in your sessions Sekisho's model settings win. The
file is in the format both OpenCode 1 and OpenCode 2 read. Each format
the environment has a default model for gets a provider of its own,
`sekisho-<env>-anthropic`, `-openai` (Chat Completions) and `-gemini`,
listing the models that API reaches:

```json
{
  "provider": {
    "sekisho-pay-anthropic": {
      "npm": "@ai-sdk/anthropic",
      "options": {
        "baseURL": "{env:SEKISHO_RUN_URL}/env/pay/anthropic/v1",
        "apiKey": "{env:SEKISHO_RUN_KEY}",
        "headers": { "x-sekisho-tool": "opencode" }
      },
      "models": { "claude-sonnet-4-5": {} }
    }
  },
  "model": "sekisho-pay-anthropic/claude-sonnet-4-5"
}
```

`model` is the first default (anthropic, then openai, then gemini) and
`small_model` the [small model](environments-and-keys.md#default-models).
The settings work only inside `sekisho run opencode`, which sets
`SEKISHO_RUN_URL` and `SEKISHO_RUN_KEY`. The three AI SDK packages ship
with OpenCode, so none is fetched from npm. Local MCP servers
are `{"type": "local", "command": [...], "enabled": true}`; they inherit
OpenCode's environment, so a setting from yours reaches them as it is.
Prompts are copied as OpenCode commands, and a plugin's commands as
`/<plugin>/<name>`; its skills and MCP servers are taken apart as for
Gemini CLI, its hooks and agents skipped. An instruction is a file of its
own, named in `instructions` by its absolute path, since OpenCode searches
a relative one only up to the Git root; entries of yours stay.

OpenCode retries an error whose text holds `429`, `500`, `502`, `503`,
`504` or `524` anywhere, so a used-up budget whose name holds one of
those, such as `team-500`, is shown only after about a minute of
retries; other refusals stop it at once.

### What Kilo CLI gets

Kilo CLI, a fork of OpenCode, gets OpenCode's shapes in `.kilo/kilo.json`
(`~/.config/kilo/kilo.json` globally), `.kilo/commands/` and
`.kilo/sekisho/<env>/`. It treats a project's config as untrusted and
ignores a project file that holds any `{env:…}`, so the providers, which
need the run's variables, always go in your global `kilo.json`, and the
project file only names its model by their ID:

```json
{ "model": "sekisho-pay-anthropic/claude-sonnet-4-5" }
```

Start it with `sekisho run kilo-cli`.

### What Pi gets

| What | In a project | With `--global` |
|---|---|---|
| Model settings | the extension `.pi/extensions/sekisho-<env>.ts` | `~/.pi/agent/extensions/sekisho-<env>.ts` |
| Local MCP servers | `.pi/mcp.json` | `~/.pi/agent/mcp.json` |
| Skills | `.agents/skills/<name>/` | `~/.agents/skills/<name>/` |
| Prompts | `.pi/prompts/<name>.md` | `~/.pi/agent/prompts/<name>.md` |
| Instructions | `.pi/APPEND_SYSTEM.md` | `~/.pi/agent/APPEND_SYSTEM.md` |

(`~/.pi/agent` is `$PI_CODING_AGENT_DIR` when that is set.) Pi reads
providers from a `models.json` in its own folder only, takes their
address as written and keeps a key command's output for the whole
session, so none of them can carry the run's address or a fresh token.
Instead Sekisho writes a small extension, which Pi loads at start: only
inside `sekisho run pi` does it register the environment's providers,
`sekisho-<env>-anthropic`, `-openai` and `-gemini`, at the run's proxy
with the run's key and
[`x-sekisho-tool: pi`](gateway.md#which-coding-tool-made-a-call):

```typescript
export default function (pi: any) {
  const url = process.env.SEKISHO_RUN_URL;
  if (!url || !process.env.SEKISHO_RUN_KEY) return;
  pi.registerProvider("sekisho-pay-anthropic", {
    baseUrl: url + "/env/pay/anthropic",
    apiKey: "$SEKISHO_RUN_KEY",
    api: "anthropic-messages",
    headers: { "x-sekisho-tool": "pi" },
    models: [model("claude-sonnet-4-5")],
  });
}
```

`sekisho run pi` starts Pi with `--provider` and `--model` set to the
first default (anthropic, then openai, then gemini). Pi loads a
project's extensions, MCP servers and `APPEND_SYSTEM.md` only once you
trust the project, and `use` says so; `pi -p` can't ask and skips them,
so give it `--approve` (`sekisho run pi -- --approve -p "…"`). Prompts are copied as Pi prompt templates, and a
plugin's commands as `<plugin>-<name>`.

`APPEND_SYSTEM.md` is one file per scope, so each environment's
instructions are a section of it, as for
[Codex's `developer_instructions`](#what-codex-gets); one you wrote is
asked about before a section is added, and your text stays.

## Starting a tool with `sekisho run`

```bash
sekisho run gemini-cli
sekisho run qwen-code -- -p "Explain this repository"
```

starts the tool with its arguments (after `--`) and the terminal handed
over, and exits with the tool's exit code. Gemini CLI, OpenCode, Copilot
CLI, Pi, Qwen Code and Kilo CLI need it; Claude Code doesn't, since it
runs `sekisho token` itself, and for Codex `sekisho run codex` is `codex
--profile sekisho-<env>`.

The run takes the folder's install for the tool, else your global one:
the environment the tool takes its models from, and the others installed
for it. It asks the server for that environment's delivery document, and
from it alone decides which program starts and where tokens go, never
from the lock file, which a repository could carry. Then it listens on
`127.0.0.1` at a free port with a new random key, and starts the tool
with:

| Variable | Value |
|---|---|
| `SEKISHO_RUN_URL` | the proxy, `http://127.0.0.1:<port>` |
| `SEKISHO_RUN_KEY` | the run's key, which works only on that proxy and only while the run lasts |
| Gemini CLI: `GOOGLE_GEMINI_BASE_URL`, `GEMINI_API_KEY` | `$SEKISHO_RUN_URL/env/<name>/gemini`, and the run's key |
| Copilot CLI: `COPILOT_PROVIDER_TYPE`, `COPILOT_PROVIDER_BASE_URL`, `COPILOT_PROVIDER_API_KEY`, `COPILOT_MODEL` | `anthropic`, `$SEKISHO_RUN_URL/env/<name>/anthropic` and the `anthropic` default model when the environment has one; else `openai`, `…/openai/v1` and the `openai` default; and the run's key |

The proxy answers only requests that carry the run's key (as
`Authorization: Bearer`, `x-api-key` or `x-goog-api-key`), only under
`/env/<name>/` for the environments installed for the tool; anything
else is 401 or 404 and goes nowhere. It removes every credential the tool
sent (and a `key` in the query), adds `Authorization: Bearer` with a fresh
token, and streams the request and the answer through to the gateway. For
Gemini CLI and Copilot CLI, the proxy also sets
[`x-sekisho-tool`](gateway.md#which-coding-tool-made-a-call)
(`gemini-cli`, `copilot-cli`) on every request, replacing any copy the
tool sent. The
token is reused and refreshed as `sekisho token`'s is, so a run can last
longer than an hour. A redirect from the gateway is answered with 502 and
never followed. When the run has no token (your session has ended), the
tool gets 401 with Sekisho's reason.

Programs the tool starts, such as its shell commands and MCP servers, see
`SEKISHO_RUN_URL` and `SEKISHO_RUN_KEY`, and `sekisho token` inside the
run asks the proxy for a token, so it works without a keyring. Where no
keyring answers, `sekisho run` signs you in with a device code for the
run's lifetime and keeps the tokens in memory only. With `SEKISHO_KEY`
set, the proxy sends the environment key instead.

### Running as an agent: `sekisho run --as`

```bash
sekisho run --as report-bot gemini-cli
sekisho run --as report-bot --env pay qwen-code -- -p "Summarize the open issues"
```

starts the tool as an [agent](agents.md#acting-as-an-agent) you hold Run on,
without a key. The flags may come before or after the tool's name but not
after `--`: what follows `--` is the tool's own. The run asks Sekisho for
the agent's token (as `token --as` does, before the tool starts, so a refusal
ends the run with the server's words) and the proxy sends it in place of your
own. It is kept in the run's memory, never printed or written, and exchanged
again a few minutes before it ends, so a run can outlast an hour while your
session lives. `--env` names the environment (default: the one the tool takes
its models from) and must be one installed for the tool; the run serves that
environment alone. The delivery document, and so the models the tool is set
up with, is yours. What the agent may then use is the agent's: a model it may
not use is refused at the gateway. Inside the run, `sekisho token` and
`sekisho mcp` use the agent's token too. When you lose Run on the agent, or
your session ends, the tool's next request fails (403 or 401) within seconds.

Ctrl+C reaches the tool from the terminal; the run waits for the tool to
finish.

### Removing an environment

```bash
sekisho uninstall pay
```

removes `pay` from the folder (or, with `--global`, your own config):
every file and setting it wrote that no other installed environment still
delivers, keeping the ones you edited (`!`, unless `--force`). With no
environment named, it removes every one. `--target`, `--dir`,
`--dry-run`, `--yes` and `--force` work as for `use`. When the
environment the tools took their models from goes, the earliest
installed one left takes them over; with none left, the model settings
go too. An environment that isn't installed is an error.

## The MCP endpoint over SSH and in CI: `sekisho mcp`

```bash
sekisho mcp team --tool claude-code
```

is an MCP server on stdin and stdout that a coding tool starts as a local
server. It forwards every message to the environment's
[MCP endpoint](mcp.md), whose address it reads from Sekisho, with a token
for that endpoint alone, exchanged from your session's; with
`SEKISHO_KEY`, it sends the key. So a tool reaches the endpoint without
signing in itself: over SSH, after `sekisho login --device`, and in CI.
`--tool` names the coding tool to the gateway. How to set it up, what it
speaks, its limits and its errors are in
[MCP: over SSH and in CI](mcp.md#over-ssh-and-in-ci-sekisho-mcp).

It runs until stdin closes, or SIGTERM or Ctrl+C, and then exits within 2
seconds. Nothing but MCP messages goes to stdout; its log goes to stderr,
as much as `SEKISHO_MCP_LOG` asks for. `sekisho use` writes it into each
tool over SSH and with `SEKISHO_KEY`
([The MCP endpoint](#the-mcp-endpoint)).

## Your accounts at MCP servers: `sekisho connections`

Some of an environment's MCP servers act as you: they sign you in with
OAuth, or take a personal value such as a token. You connect each once,
and Sekisho keeps what it gets; no token reaches this machine
([Connecting your accounts](mcp.md#connecting-your-accounts)).

```bash
sekisho connections
```

lists each such server in every environment you may use (or one:
`sekisho connections list pay`) and whether you are connected:

```text
ENVIRONMENT  SERVER  STATE          SCOPES
pay          issues  not connected
pay          wiki    connected      read:pages
Connect issues in pay: `sekisho connections connect pay issues`
```

`sign in again` means the server stopped taking what Sekisho holds.
`--json` prints `{environment, server, source, url, state, scopes}` for
each, `state` being `connected`, `not_connected` or `sign_in_again`.

```bash
sekisho connections connect pay issues
```

asks Sekisho for a one-time link and opens it in your browser: it works
once, for 10 minutes, and only for you. With `--no-browser` it only
prints the link, for a browser on another machine. A server the
environment doesn't have, or one that signs nobody in, is an error naming
`sekisho connections list`.

```bash
sekisho connections disconnect pay issues
```

removes the connection, and Sekisho asks the server to revoke it. When
the server doesn't confirm that, `disconnect` says so: remove access
there if that matters.

## Checking an install with `sekisho status`

```bash
sekisho status
```

says what is installed in the folder (or, with `--global`, in your own
config) and how it stands:

```text
In /home/ada/pay-service:
  pay for claude-code, codex (models for claude-code, codex): changed on the server; run `sekisho use pay` to update
    ~ skill deploy@team
    + skill lint@team
  ops for claude-code: current
Still installed here, though quarantined on the server:
  skill notes@team (pay): run `sekisho use pay` to remove it
Spend:
  person budget ada: $1.20 of $50.00, resets 2026-12-01T00:00:00Z
Changed since Sekisho wrote them:
  ~ claude-code: .claude/skills/deploy/SKILL.md (edited)
  - claude-code: .claude/settings.local.json model (missing)
  `sekisho use` keeps your edits; `sekisho use --force` puts Sekisho's back.
Not installed by Sekisho (kept on this machine, never sent):
  claude-code: MCP server "mine" in .mcp.json
Claude Code also loads the global environment "tools": skill "review".
```

- **Each environment**, in the order installed, with its tools and the
  tools that take their models from it. Against the server's delivery
  document, it is `current` or `changed`, with each catalog entry the
  server now delivers new (`+`), at another version (`~`) or no more
  (`-`). An environment the server can't be reached for, or no longer
  gives you, says so; the rest still shows.
- **Quarantined entries** still on this machine, which the next `use`
  removes.
- **The MCP endpoint**: how the tools sign in to it, and why
  ([The MCP endpoint](#the-mcp-endpoint)), and each server that signs
  you in and that you haven't
  [connected](#your-accounts-at-mcp-servers-sekisho-connections), with
  the command that connects it. With `SEKISHO_KEY`, nothing about
  connections.
- **Your spend**: the budgets that count you, as
  [`/api/v1/me/spend`](budgets-and-spend.md#your-spend) gives them.
- **Drift**: each file and setting Sekisho wrote that was edited since,
  or is gone, from the hashes in [the lock file](#the-lock-file).
- **Moved folders**: a tool whose folder isn't the one this install used
  ([When a tool's folder moves](#when-a-tools-folder-moves)). Drift is
  checked in the one it used.
- **Unmanaged config**: MCP servers, and Claude Code's plugin
  marketplaces, in each tool's project and user config that neither this
  install nor the other scope's wrote. This list stays on the machine:
  `status` sends the server nothing about it.
- **Beside a global install**: in a folder, what a session also gets
  from a global environment the folder doesn't hold, and whose copy wins
  a shared name, as `use` says it
  ([Beside a global install](#beside-a-global-install)); for Codex and
  Pi, that the folder's instructions replace the global ones. Under
  `--global` there is nothing about folders, since Sekisho keeps no list
  of them.

`--offline` asks the server nothing, so it shows only drift, unmanaged
config and the global install. `--json` prints the same as one JSON
object (`environments`, `spend`, `quarantined`, `drift`, `unmanaged`,
`notices`).

## Checking a catalog or environments with `sekisho check`

```bash
sekisho check
sekisho check --kind skills --folder skills
sekisho check --kind environments environments/ --server
```

runs on a folder the checks Sekisho makes at a [sync](catalogs.md#syncs):
the rules for the source's [kind](catalogs.md#what-each-kind-reads)
(`catalog`, the default, `skills`, `plugins`, `prompts`, `instructions`,
or `environments` for [Git mode](environments-and-keys.md#git-mode)'s
files), exact versions for local MCP servers, names, sizes and hidden
characters. It needs no server and sends nothing anywhere. The path is
the repository (default: this folder); `--folder` is the source's folder
inside it, as the source names it.

```text
Checked /work/catalog as a catalog source: 1 entry, 1 refused, 0 warnings.
  MCP server github (servers.yaml)
Refused:
  servers.yaml: MCP server lint: invalid npm package "@acme/lint": name one exact version, as name@1.2.3
```

It exits 0 when nothing is refused and 3 when anything is, after
printing every refusal and warning with its file. Two things need the
network and are left to the sync, which says so: container image tags,
resolved to digests, and A2A agents' cards, fetched and pinned.

`--server` also asks the server, with your session or `SEKISHO_KEY`,
whether each reference names exactly one entry
([Checking references](catalogs.md#checking-references)): a toolkit's
members that aren't in the same folder, and every entry an environment
file lists. A reference that names none, or a bare name several sources
have, is refused too. `--json` prints the report as one JSON object
(`entries`, `environments`, `refused`, `warnings`, `references`,
`failed`).

In GitHub Actions, on every pull request:

```yaml
name: sekisho check
on: pull_request
jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Install sekisho
        run: cargo install --locked --git https://github.com/arindamchoudhury/sekisho sekisho-server
      - run: sekisho check --kind environments environments/ --server
        env:
          SEKISHO_URL: https://sekisho.example.com
          SEKISHO_KEY: ${{ secrets.SEKISHO_KEY }}
```

`SEKISHO_KEY` is an environment key, best [an agent's](#agents); leave out
`--server` and the two variables to check offline only.

## Environment keys

A key lets a machine where you can't sign in use one environment as you
([Environment keys](environments-and-keys.md#environment-keys)). For a CI job,
make [an agent's key](#agents) instead
(`sekisho agents keys create <agent> <env> --name ci`): it belongs to no
person and starts read-only.

```bash
sekisho keys create data-team --name build-box --expires 90d
```

prints the key's token on stdout, alone, and warns on stderr that this is
the only time it is shown: Sekisho keeps only a hash of it, and the CLI
keeps it nowhere. `--expires` takes a number of days (`30d`, at most
36,500), a date (`2027-03-01`, midnight UTC) or an RFC 3339 time, in the future and within
[the limit](environments-and-keys.md#how-long-a-key-lasts), 365 days unless an
admin sets another. Left out, or later than that, the command stops (exit 1)
and the error names the limit; only when an admin has lifted it can you leave
`--expires` out, and the key then doesn't expire. A name is unique in its environment,
among everyone's keys, revoked ones included.

`--personal-connections` makes a key that may use the accounts you connected
to MCP servers: **anyone who has it acts as you on those servers**
([Environment keys](environments-and-keys.md#environment-keys)). It can't be
added or removed later.

Three flags make a key [narrower than its environment](environments-and-keys.md#narrower-keys), each left out meaning no limit of that kind:

| Flag | Limits the key to |
|---|---|
| `--models <name>[,<name>…]` | These of the environment's models; `none` alone is no model |
| `--servers <path>[,<path>…]` | These MCP servers and A2A agents, as `mcp-servers/<source>/<name>` or `a2a-agents/<source>/<name>`; `none` alone is no server or agent |
| `--tools <path>=<tool>[,<tool>…]` | These tools of one MCP server; repeat the flag for another server |

For example `sekisho keys create data-team --name build-box --expires 90d --models gpt-5 --servers mcp-servers/github/issues --tools mcp-servers/github/issues=read,list`. Something the environment doesn't list is refused with the server's message, and no key is made. A `--tools` flag without an `=`, or one naming a server twice, is a usage error (exit 2). The limits are fixed when the key is made. `sekisho keys list --json` shows them as `limits`, with `null` for each kind that is not limited.

| Command | What it does |
|---|---|
| `sekisho keys list [--env <env>] [--json]` | Your keys: ID, name, environment, state, expiry, the day each was [last used](environments-and-keys.md#environment-keys) (`-` if none was recorded) and whether they use your connections, never a token. `--json` prints `{id, environment, name, state, suspended_by_admin, personal_connections, expires_at, last_used_on, limits, created_at}` for each |
| `sekisho keys suspend <key> [--env <env>]` | Pause a key until you resume it |
| `sekisho keys resume <key> [--env <env>]` | Let it work again (not one an admin suspended) |
| `sekisho keys revoke <key> [--env <env>]` | End it for good |

`<key>` is the key's ID, or the name of one of your keys that isn't
revoked. When keys in several environments share the name, the command
stops (exit 2) until `--env` picks one.

`env list` and `keys` act as you, so they need `sekisho login`: with
`SEKISHO_KEY` set they stop with exit 4.

## Agents

`sekisho agents` shows the [agents](agents.md) you hold a level on and
makes their keys. It acts as you, so it needs `sekisho login` too, and what
you may do is what the server allows: an agent you hold nothing on isn't
there for you (the same error as for a name that doesn't exist).

| Command | What it does |
|---|---|
| `sekisho agents list [--json]` | The agents you hold a level on: name, your levels, whether it is disabled, its A2A entry and description. `--json` prints `{name, description, entry, disabled, levels}` for each |
| `sekisho agents keys list <agent> [--json]` | Its keys, for those who hold Run or Manage: ID, name, environment, state, expiry, the day it was last used and who made it, never a token. `--json` prints `{id, environment, name, state, suspended_by_admin, creator_email, expires_at, last_used_on, created_at, …}` |
| `sekisho agents keys create <agent> <env> --name <name> [--expires <when>] [--models …] [--servers …] [--tools …]` | Make a key for the agent (you hold Run) and print its token, this once. The three flags limit it as they do for [`sekisho keys create`](#environment-keys); rotating the key keeps them |
| `sekisho agents keys rotate <agent> <key> --name <new name> [--env <env>] [--expires <when>]` | Make a new key for the same environment and print its token; the old one works for up to 24 more hours |
| `sekisho agents keys suspend`, `resume` or `revoke <agent> <key> [--env <env>]` | Pause a key, let it work again (not one an admin suspended) or end it for good |
| `sekisho agents grants request <agent> <entry> <tool>…` | Ask for tools of a server for an agent (you hold Manage). `<entry>` is `mcp-servers/<source>/<name>`; for an A2A agent, `a2a-agents/<source>/<name>` and the tool `*`. The entry's owner or an admin decides |
| `sekisho agents grants list <agent> [--json]` | Its grants in every state, who asked and who decided, and whether an approved one is `(changed since)`. `--json` prints `{agent, entry, tool, state, requested_by_email, approved_by_email, stale, description, digest}` for each |
| `sekisho agents grants revoke <agent> <entry> <tool>` | Take a grant away, in any state |

`--expires` takes what `sekisho keys create` does, but at most 90 days
(`90d`, or a date or time within 90 days): longer is a usage error (exit 2)
before any request. Left out, the key lives 90 days. The token is printed
alone on stdout, with a warning on stderr that it is shown this once.
`<key>` is the key's ID, or the name of one of the agent's keys that isn't
revoked, with `--env` when several environments' keys share the name. The
key works only while you hold Run on the agent and may use the environment
([Agents](agents.md#keys)).

## Grants

`sekisho grants` is for the owners of catalog entries, and admins, who decide
what [agents may call](agents.md#what-an-agent-may-call) beyond their
read-only default. It acts as you, so it needs `sekisho login`.

| Command | What it does |
|---|---|
| `sekisho grants pending [--json]` | The requests waiting for you, and the approvals that ended because the tool changed (`changed since`): on entries you own, or all of them for an admin. Each shows the agent, entry, tool, who asked, what the server says the tool does and the DIGEST of the definition (`--json` has the same as `digest`) |
| `sekisho grants approve <agent> <entry> <tool> [--digest <hex>]` | Let the agent call the tool. It shows what `grants pending` shows for it, which has only the start of the description, and asks; the approval covers the whole definition, title and schemas too, as it was then. With `--digest`, the DIGEST you read in `grants pending`, it doesn't ask; without a terminal, `--digest` is needed. If the tool has changed since you read it, nothing is approved (exit 1). If the server changes the tool later, the grant waits to be approved again. Without `--digest` it finds only what `grants pending` lists: a tool that was refused must be asked for again first |
| `sekisho grants refuse <agent> <entry> <tool>` | Refuse a request, or stop an approved grant working |

`<entry>` is `mcp-servers/<source>/<name>` or `a2a-agents/<source>/<name>`
(with the tool `*`). A request you made yourself can't be approved by you,
unless you are an admin (exit 1). For anyone who isn't the owner or an
admin, a request is not there (exit 1). What a tool says about itself is written
by its server: control characters and hidden ones (bidirectional overrides,
zero-width and tag characters) are replaced by spaces before it is printed, and it
is never to be taken as an instruction.

## Exporting the audit

```bash
sekisho audit export events --from 2026-12-01T00:00:00Z \
  --to 2027-01-01T00:00:00Z -o events-2026-12.ndjson
```

saves the [audit records](audit.md#exports) written in that time as a file:
`events`, or `calls` for model, MCP and agent calls. An admin or an auditor gets
everyone's, anyone else [their own](audit.md#who-reads-what). It acts as you,
so it needs `sekisho login`; a program with an [audit key](audit.md#audit-keys)
asks the API itself. `--from` and `--to` are at most 31 days apart, and
`--format csv` makes a CSV instead of NDJSON.

It prints the file's path, its size in bytes and its SHA-256, which is also on
[the export's own record](audit.md#checking-a-file). The file gets its name only
once it is whole; until then a file of that name that was there stays as it
was. If the download is cut, you press Ctrl-C, or nothing comes for 30 seconds,
the command exits with 1 and leaves no file. On Linux and macOS only you can read the file.

## Settings

| Variable | Meaning |
|---|---|
| `SEKISHO_URL` | The server, used before the one in `config.json` |
| `SEKISHO_KEY` | An environment key. `sekisho token` prints it, and nothing is read from the credential store. With `SEKISHO_URL`, no config file is needed: for CI |
| `SEKISHO_CONFIG_DIR` | One folder for `config.json` and `refresh.lock`, instead of the defaults below |
| `SEKISHO_RUN_URL`, `SEKISHO_RUN_KEY` | Set by [`sekisho run`](#starting-a-tool-with-sekisho-run) for the tool it starts; `sekisho token` then asks the run's proxy |
| `SEKISHO_MCP_LOG` | How much [`sekisho mcp`](#the-mcp-endpoint-over-ssh-and-in-ci-sekisho-mcp) logs on stderr: `off`, `error` (the default), `info` or `debug`. The log never holds a token or what a message says |

`config.json` holds the server URL and your email only, and on Linux and
macOS only you can read it. It is in `~/.config/sekisho`, or
`%APPDATA%\sekisho` on Windows.

## Output and exit codes

Results go to stdout; progress and warnings to stderr. An error prints
`error: <what>` and, where there is one, `hint: <what to do>`.

| Exit code | Meaning |
|---|---|
| 0 | Done |
| 1 | An error |
| 2 | The command line was wrong |
| 3 | Refused: a check failed, a name clashes with another environment's, or an answer is needed and there is no terminal |
| 4 | Not signed in |

Once the tool has started, `sekisho run` exits with the tool's own exit
code.
