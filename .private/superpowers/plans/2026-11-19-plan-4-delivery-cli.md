# Plan 4: Delivery CLI — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A developer runs `sekisho login`, `sekisho env list` and
`sekisho use <env>`, and each of the eight release 1 coding tools (Claude
Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Pi, Qwen Code, Kilo
CLI) calls the environment's models through the gateway with fresh
tokens, starts on the environment's default model, and has its local MCP
servers, skills, plugins, prompts and instructions, fetched from
Sekisho's pinned copy and checked before they are written. `sekisho status` shows what is
installed, whether it is current, the person's spend, quarantined content
still installed, hand edits and config Sekisho didn't install;
`sekisho uninstall` removes it; `sekisho run <tool>` keeps tools that
can't run a command on fresh tokens; `sekisho check` checks catalog
sources and Git-mode environments in CI.

**Architecture:**
- **One binary, a new library.** A crate `sekisho-cli` holds the
  developer commands, the credential store, the install engine and one
  adapter per tool. The `sekisho` binary (still in `sekisho-server`) gains
  its subcommands beside `serve`, `migrate`, `admin-link` and
  `gateway-agent`; a client-only build is plan 8's packaging question.
- **The server answers one delivery document per environment.** A new
  route gives a person who may use an environment, or that environment's
  key, everything `use` writes: gateway URL, models and the client APIs
  that reach each, effective default and small models, the delivered
  entries with their applied revisions and file hashes, the quarantined
  entries to remove, install-wide package registries, and (from plan 5)
  the MCP endpoint. Files come from a content-addressed route limited to
  what that environment delivers. Nothing is fetched from Git hosts.
- **The install engine is tool-agnostic; adapters are pure.** An adapter
  turns the delivery document into whole files and keyed writes into
  shared JSON or TOML files, for a project folder or the user's global
  config. The engine checks every path and file, asks before touching
  anything it didn't write, writes atomically, records a lock file, shows
  a `+ ~ -` diff, and removes what an environment no longer delivers.
- **Fresh tokens two ways.** Tools that run a command for their key
  (Claude Code's `apiKeyHelper`, Codex's `auth.command`) call `sekisho
  token`. The others (Gemini CLI, Qwen Code, OpenCode, Kilo CLI, Pi,
  which caches its command's output for the whole process, and Copilot
  CLI, whose key command runs before every request: D232, amended in
  Task 8) start through `sekisho run`,
  whose loopback proxy swaps a per-run secret for a fresh Sekisho token
  on every request (D191).
- **Tokens live in the operating system's keyring**, never in a file:
  macOS Keychain, Windows Credential Manager, Secret Service, or on Linux
  without one the kernel's keyutils session keyring; with none at all
  (also Windows over SSH or in a service, where Credential Manager can't
  be reached), `sekisho run` keeps them in memory for the tool's lifetime
  (D195). On Windows the entry stays on this machine: it never roams with
  the profile (D213).

**Tech Stack:** as plans 1–3 (Rust 1.99.1, edition 2024, clap 4.6.7,
axum 0.8.9, sqlx 0.9.0, reqwest 0.13.5 plain HTTP, hyper 1.12.0 with
hyper-rustls 0.27.10 and `ring` for TLS, rustls-platform-verifier 0.7.1,
serde_json 1.0.154, serde_yaml_ng 0.10.0, sha2 0.11.1, url 2.5.8,
tempfile 3.27.0, testcontainers 0.28.0). New (checked 2026-11-19 with
`pin-versions.sh`, each at least 14 days old): `keyring` 4.2.0
(features `apple-native-keyring-store/keychain`,
`windows-native-keyring-store`, `zbus-secret-service-keyring-store`,
`linux-keyutils-keyring-store`), `keyring-core` 1.0.1 (keyring's own
core, already in its tree; used directly for
`Entry::new_with_modifiers`, so a Windows entry gets
`persistence: Local`, D213), `toml_edit` 0.23.9 (edits Codex's TOML
keeping the user's comments), `open` 5.4.5 (opens the browser), `fs4`
1.1.0 (file locks), `etcetera` 0.11.0 (config and home folders),
`similar` 3.2.1 (the per-file diff behind `--dry-run`). PostgreSQL 18,
agentgateway v1.7.0 and Dex v2.46.1 unchanged.

**The tools, as read on 2026-11-19** (shallow clones in the session
scratchpad; Claude Code from its documentation, being closed source).
The e2e image pins, for each, the newest release at least 14 days old
when Task 12 runs (newest on 2026-11-19 in brackets):
`@anthropic-ai/claude-code` [2.1.328], `@openai/codex` [0.170.0],
`@google/gemini-cli` [0.69.0], `opencode-ai` [1.19.6], `@github/copilot`
[1.0.114], `@earendil-works/pi-coding-agent` [1.5.2; the old
`@mariozechner/pi-coding-agent` stopped at 0.73.1], `@qwen-code/qwen-code`
[0.28.0], `@kilocode/cli` [7.8.27].

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`:
sections 4 (goal 10), 9.2 (default and small models), 9.7 (local MCP
servers), 9.9 ("Checked in CI", "Restricted networks", quarantine on
machines, applied times), 9.10 (all of it), 10 (keyring, redirects,
no long-lived secrets in tool files), risks 5 and 8, and section 14's
plan 4 decisions (D190–D191 and D215, the owner's, D190 reversed by
D215; D192–D214 and D216, ours), and the instructions decisions added
on 2026-11-22 (D220, the owner's; D221–D225, ours; design 9.9
"Instructions" and 9.10 "Instructions on machines"), and the coding
tool decisions of the same day (D226, the owner's; D227–D230, ours;
design 9.6 "The coding tool behind each call"). Plan 1c's minor M7
(Gemini's streamed JSON array).

**Starting point:** `main` at `12eba3b`, plus this plan's decisions in
the docs audit (`decisions.tsv`, the README's delivery lines).

**Out of scope:**
- the environment's MCP endpoint, MCP sign-in and pre-registered MCP
  client IDs being served (plan 5): adapters write the endpoint and the
  client ID only when the delivery document carries them, which it starts
  doing in plan 5; plan 4 tests that writing with fixtures;
- Gemini CLI's own remote-agent files for A2A agents (release 2);
- a client-only `sekisho` build, release binaries, signing and
  `sekisho upgrade` (plan 8);
- enforced settings for each tool and finding unmanaged config across a
  company (release 2, release 4's device agent);
- installing one item of an environment (ACH's `--only`) and a `clone`
  command;
- required instructions added to each model request at the gateway
  (release 2, after a spike, D225), and path-scoped instructions as a
  catalog kind (only plugins' own `instructions/` carry `applyTo`, D224).

## What ACH and Obot do (rule 7)

Read on 2026-11-19, each clone fetched first: ACH `79093d9` (v1.1.22,
pulled from `42ab2fc`), Obot `b0c008e37` (pulled from `8175282f3`). Read
only.

| Question | ACH | Obot | Sekisho |
|---|---|---|---|
| Sign-in and token storage | OAuth code flow with PKCE on a loopback port, or the device flow, after registering itself by DCR; the refresh token in `~/.config/ach/config.yaml` (mode 0600); refresh under a file lock, since refresh tokens rotate (`internal/cli/oauthlogin`, `config`). On Windows the same plain-text file under `%USERPROFILE%\.config\ach`, its mode check skipped (`skipModeCheck`), the lock by `LockFileEx` (`internal/cli/lock/lock_windows.go`) | One long-lived bearer token per server URL in the OS keyring (`zalando/go-keyring`), `OBOT_TOKEN` to bypass it (`pkg/cli/internal/credentials`, `token.go`); no refresh. On Windows go-keyring v0.2.8 writes through `danieljoos/wincred` v1.2.3: raw UTF-8 bytes up to 2,560, `PersistLocalMachine` (`wincred.go` `NewGenericCredential`) | The pre-registered public client `sekisho-cli` (plan 2), code flow or device flow; refresh and access tokens in the keyring, keyutils on headless Linux, memory under `sekisho run` or wherever no keyring answers (D195); refresh under a file lock as ACH. On Windows one Credential Manager entry, UTF-8 bytes, local-machine persistence as Obot's, never keyring-rs's roaming default (D213) |
| Plain HTTP | Refused, localhost included, unless `--insecure` | — | Refused except to loopback addresses; redirects never followed (D197) |
| What tools get | Claude Code, Codex, Gemini CLI, OpenCode, Pi; model wiring only with `--models`, Claude Code and Codex only; the gateway key written in plain text into each tool's MCP config (`x-ach-key`), with `.gitignore` entries as the guard | `obot setup` installs skills into `~/.claude/skills` and `~/.agents/skills` only; copy-paste snippets for each tool's model provider, with a long-lived key in an environment variable (`docs/docs/llm-gateway/connect-clients.md`) | All eight tools, models always (D62's default models), no secret in any file: commands or `sekisho run`'s per-run secret |
| Codex's model provider | Written into the project's `.codex/config.toml` | Snippet for `~/.codex/config.toml` | In Codex's home: Codex 0.170 ignores `model_provider` and `model_providers` in project config (`PROJECT_LOCAL_CONFIG_DENYLIST`, `codex-rs/config/src/loader/mod.rs`), so ACH's project installs never take effect for models (D192) |
| Tools that can't run a command | `ach-cli launch claude` runs a loopback proxy for Claude Code only | Long-lived keys | `sekisho run <tool>` for every tool (D191, D194) |
| Plugins | Translated per tool by route rules; hooks dropped everywhere; Claude Code plugins copied in as loose files | No plugins | Claude Code gets a real plugin marketplace on disk, so hooks and agents work as written (D193); others translated, hooks skipped with a warning (D205) |
| Several environments in one folder | Supported, and they union in the tool's files; a skill name another environment holds is installed as `<env>-<name>` (`state/foreign.go`, `hydrate/wiring.go`); plugins and MCP keys last-wins, so the last install decides which environment an MCP server's calls go under; no count of which environments use a file or key, so uninstalling one removes the other's files, the model settings included | User level only, one server's catalogs | Supported, and they add up: each tool takes its models from one of them; any name two environments deliver with different content refuses the install; the same entry delivered by both is shared and counted per environment, so uninstalling one keeps the other's; each environment's MCP endpoint has its own name (D215, D216) |
| A project install and a global install together | Separate state files, `.ach/<env>/` and `~/.ach/<env>/`, neither aware of the other (`internal/cli/state/path.go`) | User level only, so never both | Both kept, the tool layers them; `use` and `status` say what the global environment adds and which wins each shared name (D214) |
| Files the user owns | Refused unless `--force`; identical content adopted | `replaceDir` removes the target folder whatever is in it | Asked on a terminal, refused otherwise unless `--yes` (D202) |
| Removing what left the environment | Only with `--sync` (runtime keys always) | — | Every `use`, including quarantined entries; edited files kept and reported (D203) |
| Dry run, diff | `--dry-run`, `+ ~ - !` items | — | Same shape (D203) |
| Path checks | No `..`, no absolute paths, no link out of the workspace; whole-file writes refuse unowned files | No `..`, no absolute or drive paths, no `:`, no symlinks; 200 files, 100 MiB per skill archive | Both, plus the SHA-256 the server recorded and a hidden-character scan of every file (D207) |
| Unmanaged config | — | `obot scan` sends each device's MCP servers, skills and plugins to the server | Reported on the machine only, never sent (decided) |
| CI check | — | `obot mcp validate-catalog` | `sekisho check`, offline or `--server` (decided) |
| Team instructions (read 2026-11-22: ACH `fc69e6c`, Obot `1bdd468d5`) | An `Instruction` kind since v1.2.0 (`7df2427`, 2026-11-21): Markdown without frontmatter, at most 23,900 bytes, written as a rules file per tool (`.claude/rules/ach-<name>.md`, OpenCode's absolute `instructions` glob, Cursor, Antigravity, a Pi extension); Codex gets none; a plugin's top-level `AGENTS.md` no longer written into the user's `CLAUDE.md` (a security fix) | None (its `Instructions` fields are human MDM steps) | An `instructions` kind (D220): 4 KiB each, 16 KiB per environment, any invisible character refused (D221); a file of Sekisho's own per tool with its origin heading, Codex through `developer_instructions`, Pi through `APPEND_SYSTEM.md`, Gemini CLI through an import block (D222); never a repository's root files (D223) |

## Global Constraints

- Everything in plans 1, 1b, 1c, 1d, 2 and 3 still applies:
  - agentgateway unmodified at v1.7.0; this plan renders nothing new;
  - hooks fail closed;
  - PostgreSQL the only stateful dependency;
  - money in integer micro-USD;
  - **a Sekisho token never reaches a provider**: the gateway strips it
    (plan 1d, D137), and `sekisho run`'s proxy sends tokens only to the
    environment's gateway origin;
  - **no long-lived secret in any coding tool's file**: files hold
    commands (`sekisho token`) or references to `sekisho run`'s per-run
    variables, never a session token, refresh token or environment key.
    `SEKISHO_KEY` is read from the process environment only.
- **Tokens:** the refresh token and the access token (with its expiry)
  are kept only in the credential store (D195), never in a file, never in
  argv, never logged. The access token is reused until 5 minutes before
  it expires; a refresh runs under an exclusive lock on
  `<local dir>/refresh.lock` (`fs4`), and a waiter re-reads the store
  after taking the lock before refreshing again. `<local dir>` is
  `SEKISHO_CONFIG_DIR` when set, else `etcetera`'s cache folder plus
  `sekisho` (`~/.cache/sekisho`; `%LOCALAPPDATA%\sekisho` on Windows, so
  the lock never sits in the roaming `%APPDATA%`, which folder
  redirection can put on a network share).
- **The server URL (D197):** `https://`, or `http://` to a loopback
  address (`127.0.0.1`, `[::1]`, `localhost`); any other `http://` only in
  an `e2e` build with `SEKISHO_E2E_PLAIN_HTTP=1`. No user info, query or
  fragment. The CLI never follows a redirect: a 3xx is an error naming
  the status. Every request carries `User-Agent: sekisho/<version>`.
- **Config file:** `<config dir>/config.json` (`etcetera`'s choice:
  `~/.config/sekisho` on Linux and macOS, `%APPDATA%\sekisho` on
  Windows; `SEKISHO_CONFIG_DIR` overrides), holding the server URL and the
  signed-in person's email only (D196). `SEKISHO_URL` overrides the URL;
  `SEKISHO_URL` with `SEKISHO_KEY` needs no config file at all.
- **Fail closed when installing:** a file whose SHA-256 differs from the
  delivery document's, a path that leaves its root, a symlink in a path
  Sekisho writes through, a critical hidden character, a file over the
  limits, or an answer the CLI can't parse stops that environment's
  install before anything is written. Writes are atomic per file
  (temporary file and rename in the same folder); a failed install leaves
  the previous files and lock in place.
- **Limits (D207):** plan 3's per-file and per-entry limits, checked
  again on the machine; at most 2,000 files and 200 MiB per install.
- **Several environments in one folder (D215, D216):** a project folder,
  and the global scope, can hold several environments, and they add up:
  every environment's MCP servers, skills, plugins and prompts are
  installed together. `use b` where `a` is installed adds `b`; it
  replaces nothing. Each tool takes its models from one of them, its
  *model environment*: the first installed for that tool, or the one
  named by `use <env> --models`. A name two environments deliver with
  different content (the same file path or the same key for one tool)
  stops that `use` before anything is written, exit 3, naming the kind,
  the name and the environment that holds it; the same catalog entry at
  the same digest is shared, and counted per environment like D201's
  shared files; the same entry at another digest is updated for every
  environment holding it, never a clash (D219).
- **Install-wide names for skills and local MCP servers (D217, D218):**
  their names are unique across the install, checked at sync (Task 3b),
  so two environments only share a skill or local server's name when it
  is the same entry. Clashes that remain for Task 4's check: prompts,
  plugins, and what a plugin translated into loose files brings
  (D205).
- **A project install and a global install together (D214):** they are
  two installs with two locks, and the tool, not Sekisho, combines them
  by its own precedence. Sekisho neither merges nor hides one with the
  other. When the same tool has both and they are different
  environments, `use` and `status` list what a session in the folder
  also gets from the global environment and, for each name both define,
  which one the tool uses (the adapter's `layering`). Nothing is refused:
  the person may use both environments already. `sekisho run` and
  `sekisho token` take the folder's model environment for the tool
  first, then the global one's.
- **Never touch the user's own content without asking (D202):** a whole
  file Sekisho didn't write that exists with different content, or a key
  in a shared JSON or TOML file that exists with a different value Sekisho
  didn't write, is asked about on a terminal and refused otherwise, unless
  `--yes`. Identical content is adopted into the lock.
- **Output:** results on stdout, progress and warnings on stderr;
  `--json` on `env list`, `status`, `keys list` and `check`; errors as
  `error: <what>` and, where there is one, `hint: <what to do>`. Exit
  codes: 0 done, 1 error, 2 usage, 3 refused (a check failed or an
  answer is needed and there is no terminal), 4 not signed in.
- **Dependencies:** only those in Tech Stack, at the pins there. Any task
  that changes `Cargo.lock` runs
  `bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
  before its commit and applies the `cargo update --precise` pins it
  prints.
- **Write each adapter from the tool's own source or docs, and check its
  output against the real program** (Task 12). Port no third-party code
  (OpenPackage, ACH, Obot); ACH's notes record that OpenPackage's OpenCode
  export was invalid.
- **Rust 1.100.0 is due on 2026-11-26** (`CLAUDE.local.md`): its bump is
  its own commit between this plan's tasks.
- **Hygiene:** LF line endings. Never `git add` anything under `.private/`,
  `.superpowers/` or `CLAUDE.local.md`; check
  `git status --short --ignored` before committing. Commit only the paths
  each task names.
- **Git:** work and commit directly on `main`, each commit after the user's
  yes; never push.
- **Bookkeeping after every task:**
  - tick its steps here;
  - append to `.superpowers/sdd/2026-11-19-plan-4-delivery-cli/progress.md`;
  - keep the plans index row current;
  - add the commit to `CLAUDE.local.md`;
  - add an *As built* note wherever the code differs from this plan, and
    every tool fact a step verified;
  - **update `docs/` in the same task**, from the code as built, for
    anything the task lets people, admins, operators or clients do or see,
    and `README.md` likewise.

  When the plan is done, an independent reviewer (fresh context, the most
  capable model) reviews its whole range before the user pushes: the
  code, and `docs/` and the README against the code as built: every claim
  the range touched is true (statuses, error codes, fields, limits,
  settings, defaults, commands, flags, file paths each tool reads,
  examples); everything the range changed that anyone can see is
  documented and nothing is still described the old way; the "not yet
  proven end to end" list is honest; links and anchors resolve. Wrong
  docs are findings like wrong code, graded by their effect: docs that
  would put a token in a file, break an install or misstate spend are
  Important.

## Decisions this plan records

- **D190 (decided, 2026-11-19; reversed the same day by D215):** one
  environment per project folder, for every tool; the global scope one
  per tool.
- **D215 (decided, 2026-11-19):** a project folder, and the global
  scope, can hold several environments, and they add up: every
  environment's MCP servers, skills, plugins and prompts are installed
  together, and each tool takes its models from one of them, since a
  tool session talks to one model route. Two environments delivering
  different content under the same name refuse the install; nothing is
  renamed. Toolkits remain the way to give one environment several
  teams' content.
- **D191 (decided, 2026-11-19):** `sekisho run <tool> [-- args]` starts a
  tool behind a loopback proxy that swaps in fresh Sekisho tokens, for the
  tools that can't run a command for their key.
- **D192 (our call):** Codex's model provider lives in Codex's home, since
  Codex ignores it in project config: a project install writes the
  profile file `$CODEX_HOME/sekisho-<env>.config.toml` (Codex's
  `--profile`), which `sekisho run codex` selects and `use` prints;
  `--global` writes the same keys into `$CODEX_HOME/config.toml`. MCP
  servers, skills and the rest stay in the project. The same applies to
  any tool whose project config can't name a provider (Kilo CLI's
  `{env:}`, and Pi if its `models.json` is read only from its agent
  folder): provider entries go to the user's config, named
  `sekisho-<env>-<format>`, and the project selects them where the tool
  allows.
- **D193 (our call):** Claude Code's settings go in
  `.claude/settings.local.json` (project; Claude Code keeps it out of Git
  and applies it without the folder-trust step) or
  `~/.claude/settings.json` (`--global`): `apiKeyHelper`, `model`, and in
  `env` `ANTHROPIC_BASE_URL`, `ANTHROPIC_DEFAULT_OPUS_MODEL`,
  `ANTHROPIC_DEFAULT_SONNET_MODEL` and `CLAUDE_CODE_SUBAGENT_MODEL` (the
  default), `ANTHROPIC_DEFAULT_HAIKU_MODEL` (the small model, else the
  default) and `CLAUDE_CODE_API_KEY_HELPER_TTL_MS` (`3000000`, 50
  minutes), written only by the tool's model environment (D216). Plugins
  are delivered as a local directory marketplace per environment at
  `.sekisho/claude-plugins/<env>/` (or `<config dir>/claude-plugins/<env>/`
  for `--global`), registered in `extraKnownMarketplaces` and turned on in
  `enabledPlugins`, so Claude Code loads commands, agents, hooks, skills
  and MCP servers as the plugin wrote them, namespaced by Claude Code.
- **D194 (our call):** `sekisho run` binds `127.0.0.1` on a free port,
  makes a 32-byte random secret, and starts the tool with its adapter's
  variables: `SEKISHO_RUN_URL` (the proxy's origin), `SEKISHO_RUN_KEY`
  (the secret) and the tool's own (`GOOGLE_GEMINI_BASE_URL`,
  `GEMINI_API_KEY`, `COPILOT_PROVIDER_*` and so on). The proxy answers
  only requests carrying the secret in the header the tool sends its key
  in (`Authorization`, `x-api-key` or `x-goog-api-key`), only under the
  `/env/<name>/` path of an environment installed for the tool in that
  scope (the model environment's, and from plan 5 each one's MCP
  endpoint, D216), removes every credential header,
  adds `Authorization: Bearer <fresh token>`, and streams the request and
  answer through to the gateway origin, never following redirects. It
  ends with the tool and returns its exit code. Inside a run,
  `sekisho token` asks the proxy (`GET /token` with the secret), so it
  works without a keyring.
- **D195 (our call):** the credential store is the OS keyring through
  `keyring` 4.2.0, service `sekisho`, account the server's origin; on
  Linux without Secret Service, the kernel keyutils session keyring
  (until logout or reboot, and over SSH); with neither, `login` says so
  and stores nothing, `sekisho run` signs in for its own lifetime and
  holds the tokens in memory, and CI uses `SEKISHO_KEY`. "Neither"
  includes a keyring that answers `NoStorageAccess` or `NoDefaultStore`
  on any platform: on Windows, Credential Manager answers
  `ERROR_NO_SUCH_LOGON_SESSION` in a logon without the person's password
  (OpenSSH with a key, a service, a scheduled task that doesn't store the
  password). WSL runs the Linux build, so it uses Secret Service or
  keyutils, never Windows' Credential Manager. Windows' details are D213.
- **D196 (our call):** one signed-in server at a time; `login` to another
  replaces it (and ends the old session).
- **D197 (our call):** the CLI's server URL rule and no redirects (Global
  Constraints).
- **D198 (our call):** the delivery document,
  `GET /api/v1/me/environments/{name}/delivery`, and its files,
  `GET /api/v1/me/environments/{name}/blobs/{sha256}`, for a person who
  may use the environment or a key of that environment; the same 404 for
  an environment that doesn't exist and one the caller can't use.
  `SEKISHO_GATEWAY_URL` says where clients reach agentgateway (default:
  `SEKISHO_PUBLIC_URL`, an ingress sending `/env/` to agentgateway).
- **D199 (our call):** install-wide package registries,
  `GET`/`PUT /api/v1/package-registries` (`npm`, `python`, admins),
  written into every local MCP server's environment as
  `NPM_CONFIG_REGISTRY` (npm runners) or `UV_DEFAULT_INDEX` and
  `PIP_INDEX_URL` (Python runners; as built in Task 5, uv having
  deprecated `UV_INDEX_URL`).
- **D200 (our call):** a local server's launch gets a publish-time cutoff
  at its entry's applied time where its runner has an absolute one:
  `npx --before=<time>` and `npm exec --before=<time>`,
  `uvx --exclude-newer <time>` and `uv tool run --exclude-newer <time>`,
  and for `pipx run` `UV_EXCLUDE_NEWER` and `PIP_UPLOADED_PRIOR_TO` in
  its environment (as built in Task 5: pipx 1.18's default uv backend
  refuses `--uploaded-prior-to` in `--pip-args`).
  Runners with only a relative age (`bunx`, `pnpm dlx`, `yarn dlx`) get
  none, and `use` warns once that their dependencies aren't held to the
  applied time; the package itself is still exact (D188).
- **D201 (our call):** the lock file is `.sekisho/lock.json` in a project,
  `<config dir>/global/lock.json` for `--global`, one per scope whatever
  the number of environments: for each environment, the delivery
  document's revision, each catalog entry's commit and digest and each
  local MCP server's exact version or image digest; each tool's model
  environment (D216); and per tool each whole file with its SHA-256 and
  each key Sekisho owns in a shared file with the SHA-256 of the value it
  wrote, each with the environments that deliver it. A file two tools
  share (Claude Code's and Copilot CLI's `.mcp.json`, `.agents/skills/`)
  is counted once per tool and environment and removed with the last.
- **D202 (our call):** files and keys the user owns (Global Constraints).
- **D203 (our call):** every `use` removes what the environment no longer
  delivers, quarantined entries included; a file or key edited since
  Sekisho wrote it is kept and reported with `!`, unless `--force`.
  `--dry-run` prints the same `+ ~ - !` list and writes nothing.
- **D204 (our call):** plugins are namespaced by plugin name; when two
  delivered plugins share a name (from different sources), each is
  installed as `<source>-<name>`.
- **D205 (our call):** content a tool can't use is skipped, with one
  warning at the end listing it; outside Claude Code, plugin hooks are
  skipped in release 1.
- **D206 (our call):** a project install lists `.sekisho/` and every file
  it wrote outside a tool's own local-settings file in a marked block of
  `.git/info/exclude`, never in the tracked `.gitignore`; the block is
  removed with the install.
- **D207 (our call):** before writing, the CLI checks each file's SHA-256
  against the delivery document, scans it with
  `sekisho_catalog::unicode::scan` (critical characters refuse the
  install, warnings are listed), and checks every path: relative, no `..`,
  no backslash, no `:` on Windows, and no symlink anywhere between the
  root and the file.
- **D208 (our call):** a tool that speaks several formats but takes one
  provider per session (Copilot CLI, Qwen Code) gets Anthropic Messages
  when the environment has an `anthropic` default, else Chat
  Completions with the `openai` default; tools that take several
  providers (OpenCode, Kilo CLI, Pi) get one per format that has a default
  and start on the first listed model (D62).
- **D209 (our call):** Sekisho's refusals stay JSON unless Task 12 finds a
  tool that shows them badly; then that tool's error shape is used for
  its routes, recorded in that task.
- **D210 (our call):** plan 1c's M7: Gemini CLI's streaming form is
  checked in Task 12; the JSON-array form is counted only if a release 1
  tool sends it.
- **D211 (our call):** `sekisho status`'s unmanaged config report reads,
  per adapter, the MCP servers and plugin marketplaces in the tool's
  project and user config, and lists the names Sekisho didn't write.
- **D212 (our call):** `sekisho check <path> [--kind <kind>]` runs
  `sekisho_catalog::check_source` (or, for `--kind environments`, the
  environment YAML's checks) offline; `--server` adds
  `POST /api/v1/check/references`, open to any signed-in person or key,
  which answers for each reference whether it names one entry. Entry
  names aren't secret: every delivery document carries them.
- **D213 (our call):** on Windows the tokens are one generic credential
  in Credential Manager, target `sekisho:<origin>`, built with
  `keyring_core::Entry::new_with_modifiers` and `persistence: Local`
  (`CRED_PERSIST_LOCAL_MACHINE`). Not `windows-native-keyring-store`
  1.1.0's default, `Enterprise`, which roams with a domain profile:
  copies of a rotating refresh token on two machines end each other's
  session (plan 2's reuse rule), and the token spreads further than it
  should. The value is `{"access", "access_expires_at", "refresh"}` as
  UTF-8 JSON written with `set_secret`, about 650 bytes for Sekisho's
  Ed25519 session token and 32-byte refresh token, under the 2,560-byte
  `CRED_MAX_CREDENTIAL_BLOB_SIZE`. `set_password` would store UTF-16 and
  halve that; two entries would make a rotation two writes that can tear.
  The other platforms keep one entry the same way. As in Obot (wincred's
  `PersistLocalMachine`, UTF-8 bytes); unlike ACH, whose Windows tokens
  sit in a plain file. Credential Manager, like Secret Service, lets any
  program running as the person read the entry; only macOS Keychain
  checks the app. `docs/cli.md` says so.
- **D214 (our call):** a project install and a global install of the
  same tool both stay, each with its own lock, and the tool layers them.
  Hiding the global install from a project isn't possible in every
  tool: Claude Code lets a personal skill (`~/.claude/skills`) win over
  a project skill of the same name, and loads user and project MCP
  servers of different names side by side. Merging them would break
  D201's one lock per scope. So each adapter states its tool's
  `layering` per content kind (models, MCP servers, skills, prompts,
  plugins): whether both scopes load, and which wins a name both define.
  `use` prints that list after the diff when the other scope holds
  another environment for the tool, and `status` shows both installs
  with the same list; the other scope's entries are Sekisho's, never in
  the unmanaged report. Plan 5's endpoint is named `sekisho-<env>`
  (D216), so the same environment in both scopes is one name, the
  project's used where a tool resolves MCP servers by name, and two
  environments' endpoints load side by side. Neither ACH nor Obot
  handles this: ACH keeps
  `.ach/<env>/state.json` and `~/.ach/<env>/state.json` without either
  knowing of the other (`internal/cli/state/path.go`, `79093d9`), and
  Obot installs at user level only (`pkg/cli/setup.go`, `skills.go`,
  `b0c008e37`).
- **D216 (our call):** how D215's environments add up.
  - **Models:** each tool in a scope has one *model environment*, kept
    in the lock: the first environment installed for that tool, or the
    one `use <env> --models` names (for the tools that `use` installs).
    Only it writes the tool's model settings (Claude Code's
    `apiKeyHelper`, `model` and model variables, Codex's profile, each
    tool's providers and `RunSpec`); the others write MCP servers,
    skills, plugins and prompts. `uninstall` of the model environment
    hands the models to the earliest-installed environment left, shown
    in the diff; with none left, the model settings go. Model calls are
    charged to the model environment, and from plan 5 each
    environment's MCP and A2A calls to that environment, so budgets and
    spend need nothing new.
  - **Clashes:** a clash is two environments writing the same file path
    or the same key for one tool with different content, after the
    adapter has rendered them (so for every content kind and every
    tool's layout at once). It refuses the `use` that would make it,
    before anything is written (exit 3, `error: prompt "deploy" is also
    delivered by environment "a"`, `hint: ask an admin to rename one, or
    sekisho uninstall a`). A later `use a` that brings a new clash stops
    the same way and leaves `a` at its installed revision. The same
    catalog entry at the same digest, as when both environments list
    one toolkit, is no clash: it is written once and counted for each
    environment, and removed with the last. Nothing is renamed, unlike
    ACH's `<env>-<name>`, so a skill or prompt never changes its name
    when a second environment arrives.
  - **What a tool holds once:** plan 5's MCP endpoint is
    `sekisho-<env>` in every tool (D214 amended), Claude Code's plugin
    marketplace `sekisho-<env>` in `.sekisho/claude-plugins/<env>/`,
    Codex's profile `sekisho-<env>` (the model environment's).
  - **Commands:** `use <env> [--models]` adds or updates one
    environment; `uninstall [<env>…]` removes the named ones, or all in
    the scope; `env list` marks each installed one and the tools that
    take models from it; `status` shows each one; `SEKISHO_KEY` reaches
    only its own environment (D198), so a second environment needs a
    signed-in person or that environment's key.
  - Evidence: ACH unions environments but renames clashing skills,
    lets the last install win for plugins, MCP keys and the model
    settings, and counts nothing, so `uninstall a` removes what `b`
    wrote (`state/foreign.go`, `hydrate/wiring.go`, `79093d9`); Obot has
    no environments on the machine (`b0c008e37`).
- **D217 (decided, 2026-11-21):** a skill's name, and a local MCP
  server's name, is unique across the install, not only within its
  source. Research: `.private/research/catalog-naming.md` (2026-11-21:
  ACH `2855a07`, Obot `1bdd468d5`, APM `e74759bca`, Codex `1145028`,
  OpenCode `b310a05`, the Claude Code, Gemini CLI, Copilot CLI and Pi
  docs). Skills are flat in Gemini CLI, Qwen Code, OpenCode, Kilo CLI
  and Pi, namespaced only inside plugins in Claude Code, Codex and
  Copilot CLI; a local server's name is a config key that prefixes its
  tools' names. Prompts can take a subfolder namespace, plugins have
  their marketplace, and toolkits, A2A agents and remote MCP servers are
  named by Sekisho.
- **D218 (our call, 2026-11-21):** checked at sync, in `record_sync` and
  again in `apply_source`, under one transaction-scoped advisory lock: a
  skill, or an MCP server whose recorded version runs locally, whose
  name another source's entry of that kind already holds with an
  applied version (removed upstream or not) is refused like any refused
  entry, with the reason `skill "deploy" is already source
  "team-skills"'s; skills' names are unique across the install`; the
  entry applied first keeps the name. A plugin's own skills and servers
  aren't catalog entries and are left to Task 4's clash check. No
  migration: a local server is known from its revision's runtime, which
  no index can see.
- **D219 (our call, 2026-11-21, amends D216):** the same catalog entry
  at another digest is no clash: `use` writes the delivered digest (the
  entry's current version) for every environment holding it, updates
  their counts, and lists it as `~` updated.
- **D220 (decided, 2026-11-22):** release 1 has an `instructions`
  catalog kind, listed by environments and toolkits, which `use`
  delivers as files of Sekisho's own that each tool loads at every
  session start. Research: `.private/research/instruction-files.md`.
  Built in Task 7b, then in Tasks 8 and 9 for their tools.
- **D221 (our call, 2026-11-22):** a kind of its own; plain Markdown
  without frontmatter; at most 4 KiB each and 16 KiB per environment
  (toolkits included); any zero-width, bidirectional or tag character
  refuses it, at sync and at `use`; kept in order.
- **D222 (our call, 2026-11-22):** where each tool loads it (design
  9.10's table): Claude Code and Qwen Code rule files, Copilot CLI
  `.github/instructions/*.instructions.md` with `applyTo: "**"`, OpenCode
  and Kilo CLI files named by absolute path in `instructions`, Codex
  `developer_instructions`, Pi `APPEND_SYSTEM.md` (the last two joined
  per scope; a project value replaces the global one, which `use` and
  `status` say, D214), Gemini CLI an import block in `GEMINI.md`
  (an extension for `--global`). Each file opens with a heading naming
  its environment and instruction. A person's own `GEMINI.md`,
  `APPEND_SYSTEM.md` or `developer_instructions` is asked about (D202).
- **D223 (our call, 2026-11-22):** never a root `AGENTS.md`,
  `CLAUDE.md`, `.claude/CLAUDE.md`, `AGENTS.override.md` or
  `.github/copilot-instructions.md`, and never a plugin's top-level
  `AGENTS.md`; the engine refuses such a write.
- **D224 (our call, 2026-11-22):** plugins' `instructions/` (APM) go to
  the same places; path-scoped ones (`applyTo` other than `**`) only to
  Claude Code and Qwen Code (`paths:`) and Copilot CLI (`applyTo`),
  skipped elsewhere with the warning (D205); not counted in the 16 KiB,
  but `use` warns when a tool's always-loaded text from Sekisho passes
  it.
- **D225 (our call, 2026-11-22):** not through MCP server instructions
  or session-start hooks; required instructions at the gateway wait for
  release 2, after a spike.
- **D226 (decided, 2026-11-22):** each model call records which coding
  tool made it, and its version, for reports only, from a header that
  `use` and `run` send; plan 4 sends the header (Task 7c, then Tasks 8
  and 9), plan 6 records and reports it. Research:
  `.private/research/coding-tool-attribution.md` (Qwen Code sends
  `claude-cli/<its version>` to any non-Anthropic base URL, so the
  User-Agent alone misattributes).
- **D227 (our call, 2026-11-22):** `x-sekisho-tool: <adapter name>`,
  written into each tool's config where it takes headers, by `run`'s
  proxy for Gemini CLI and Copilot CLI (amended 2026-11-25 in Task 7c:
  Gemini CLI's through the proxy, not `GEMINI_CLI_CUSTOM_HEADERS`),
  removed before the provider.
- **D233 (decided, 2026-11-27, in Task 9):** Pi gets its models from a
  fixed extension `sekisho use` writes, `.pi/extensions/sekisho-<env>.ts`
  (`<agent-dir>/extensions/` globally), which only inside `sekisho run
  pi` registers the environment's providers with `pi.registerProvider`
  from `SEKISHO_RUN_URL` and `SEKISHO_RUN_KEY`; `models.json` takes a
  literal `baseUrl` and caches a `!command` key for the process.
- **D232 (our call, 2026-11-27, in Task 8):** Copilot CLI starts
  through `sekisho run` with the run's key in `COPILOT_PROVIDER_API_KEY`,
  not `COPILOT_PROVIDER_API_KEY_COMMAND`, which runs before every provider
  request; the proxy keeps a fresh token in memory and adds
  `x-sekisho-tool`.
- **D228–D230 (our calls, 2026-11-22):** plan 6's: `extAuthz` checks the
  name, parses the version from the User-Agent, takes a session ID from
  headers only, never uses any of it for access, budgets or prices; the
  raw User-Agent stays in the audit; views by tool and a versions page;
  MCP's `clientInfo` in plan 5. Nothing in plan 4 reads the header.

## Review Focus

1. **A token in a file or on the wire to the wrong place**: a session
   token, refresh token or `SEKISHO_KEY` written into any tool's file,
   argv, a log line or an error; `sekisho run`'s proxy forwarding to
   another origin, outside `/env/<name>/`, after a redirect, or for a
   caller without the run's secret. Tests:
   `no_tool_file_holds_a_token` (Task 6, every adapter's output),
   `the_proxy_needs_the_run_secret_and_stays_on_the_gateway` (Task 7),
   `redirects_are_never_followed` (Task 1),
   `tokens_never_reach_logs_or_errors` (Task 1).
2. **Writing outside the target or over the user's files**: a delivered
   path with `..`, an absolute path, a symlink in the project pointing
   out, a file the user wrote, a key the user set. Tests:
   `paths_cannot_leave_the_root` and `symlinks_are_never_written_through`,
   `the_users_files_and_keys_are_asked_about` (Task 4).
3. **A file that isn't what the catalog pinned**: a blob whose hash
   differs, one with a critical hidden character, one over the limits.
   Nothing of that environment is written. Tests:
   `a_changed_file_stops_the_install` (Task 4),
   `hidden_characters_stop_the_install` (Task 4).
4. **Leaking what an environment holds**: the delivery and blob routes
   answer the same for an environment that doesn't exist and one the
   caller may not use; a key reads only its own environment; a blob of
   another environment, or of a quarantined entry, is 404. Tests:
   `delivery_is_only_for_those_who_may_use_it`,
   `blobs_are_only_what_the_environment_delivers` (Task 2).
5. **Quarantined content staying on machines**: after a quarantine, the
   next `use` removes the entry's files and keys, and `status` lists it
   until then. Tests: `quarantined_entries_are_removed` (Task 4),
   `a_quarantine_reaches_the_machine` (Task 12).
6. **Refresh races**: two `sekisho token` calls at once with a rotated
   refresh token must not end the session (a reused refresh token ends
   it, plan 2). Test: `concurrent_refreshes_use_the_token_once` (Task 1).
7. **Tokens leaving the machine, or a keyring that isn't there**: a
   Windows entry that roams with the profile, an access token saved
   without its refresh token, or a missing keyring treated as an error
   instead of D195's fallbacks. Tests:
   `windows_entries_stay_on_this_machine`,
   `tokens_are_saved_in_one_write`,
   `no_keyring_falls_back_to_memory` (Task 1).
8. **One environment overwriting or removing another's** (D215, D216): a
   second environment's file or key written over the first's, a clash
   found only after some files were written, `uninstall a` removing
   what `b` still delivers, or two environments' model settings mixed
   in one tool. Tests: `a_clash_between_environments_is_refused`,
   `the_same_entry_in_two_environments_is_shared`,
   `uninstalling_one_environment_keeps_the_others`,
   `models_come_from_one_environment_per_tool`,
   `the_same_entry_at_another_digest_is_updated` (Task 4).
9. **A skill or local MCP server name held twice** (D217, D218): two
   sources syncing or applying at once both keeping one name, a remote
   server turned local in a new version slipping past, or a refused
   entry's earlier version vanishing. Tests:
   `two_sources_cannot_hold_one_skill_name`,
   `concurrent_applies_keep_one_holder`,
   `a_server_turned_local_is_checked` (Task 3b).
10. **Instructions in the wrong place or with hidden text** (D221–D223):
    a write to a repository's own `AGENTS.md`, `CLAUDE.md`,
    `AGENTS.override.md` or `copilot-instructions.md`, a plugin's
    `AGENTS.md` delivered, a Gemini or Pi file the person wrote changed
    without asking or outside Sekisho's block, an invisible character
    passing, or an environment past 16 KiB. Tests:
    `root_instruction_files_are_never_written`,
    `gemini_cli_gets_an_import_block_and_never_edits_outside_it`,
    `a_gemini_md_the_person_wrote_is_asked_about`,
    `an_instruction_with_any_invisible_character_is_refused`,
    `an_apply_that_would_pass_16_kib_keeps_the_last_version` (Task 7b).
11. **Sekisho's tool header reaching a provider, or deciding anything**
    (D227, D228): `x-sekisho-tool` forwarded upstream, a client's copy
    trusted over the proxy's, or the person's own custom headers lost when
    Sekisho's line is merged in. Tests:
    `the_tool_header_never_reaches_the_provider`,
    `providers_never_see_the_tool_header`,
    `the_proxy_sets_the_tool_header_and_overwrites_a_copy`,
    `claude_code_sends_its_tool_header_beside_the_persons_own` (Task 7c).

---

### Task 1: The CLI's sign-in: login, logout, token

**Files:**
- Create: `crates/sekisho-cli/Cargo.toml`, `src/lib.rs`, `src/config.rs`,
  `src/server.rs` (the HTTP client), `src/credentials.rs`, `src/login.rs`,
  `src/token.rs`, `src/output.rs`
- Modify: `Cargo.toml` (member dependency `sekisho-cli`; `keyring`,
  `keyring-core`, `open`, `fs4`, `etcetera`), `crates/sekisho-server/Cargo.toml`,
  `crates/sekisho-server/src/main.rs` (subcommands `login`, `logout`,
  `token`)
- Test: unit tests in each module; `crates/sekisho-cli/tests/sign_in.rs`
  (against `sekisho_testkit`'s server with `FakeDex`)
- Docs: create `docs/cli.md` ("The `sekisho` CLI": installing for now
  with `cargo install --path crates/sekisho-server`, signing in, where
  tokens are kept on each platform and who can read them, Windows over
  SSH and in services, WSL keeping its own sign-in, `SEKISHO_URL` and
  `SEKISHO_KEY`, exit codes); link it
  from `docs/README.md`; in `docs/people-and-sign-in.md` "Signing in",
  replace "isn't built yet" with `sekisho login` and keep the curl device
  flow as the way without the CLI; `docs/running.md`'s commands table
  gains the developer commands, pointing to `docs/cli.md`

**Interfaces:**
- Produces (`sekisho_cli`):
  - `config::{Config, ServerUrl}`: `ServerUrl::parse(&str) ->
    Result<ServerUrl, UrlError>` (D197); `Config::load()`/`save()`
    (`config.json`, mode 0600 on Unix, written atomically);
    `Config::server() -> Result<ServerUrl>` (`SEKISHO_URL` first).
  - `server::Server`: a reqwest client with `redirect::Policy::none()`,
    TLS through hyper-rustls with `ring` and the platform verifier
    (plan 3's `sekisho_server::catalog::outbound` pattern, moved to
    `sekisho_core` or duplicated in `sekisho-cli` as built), methods
    `get_json`, `post_json`, `get_bytes`, each taking a `Credential`;
    `ApiError { status, error, message }` from Sekisho's JSON errors.
  - `credentials::{Store, Tokens, Credential}`: `trait Store { fn
    load(&self, origin) -> Result<Option<Tokens>>; fn save(&self, origin,
    &Tokens) -> Result<()>; fn delete(&self, origin) -> Result<()> }`;
    `KeyringStore` (keyring 4.2.0's default store for the platform, then
    keyutils on Linux; one entry per origin holding `Tokens` as UTF-8
    JSON through `set_secret`/`get_secret`; on Windows built with
    `keyring_core::Entry::new_with_modifiers` and `target:
    sekisho:<origin>`, `persistence: Local`, D213), `MemoryStore`, `fn
    open_store() -> Box<dyn Store>` (a `KeyringStore` unless the keyring
    answers `NoStorageAccess` or `NoDefaultStore`, then a `MemoryStore`
    and a flag `login` reports, D195); `Tokens { access: String,
    access_expires_at: OffsetDateTime, refresh: String }` (serde, with a
    `Debug` that hides both tokens); `Credential::{Session(String),
    Key(String)}`.
  - `login::{login_browser, login_device}`: the code flow with PKCE (S256)
    on `http://127.0.0.1:<free port>/callback` with `state`, checking the
    callback's state and origin; the device flow polling at `interval`,
    adding 5 s on `slow_down`; both for client `sekisho-cli`.
  - `token::current(&Server, &dyn Store) -> Result<Credential>`:
    `SEKISHO_KEY` first; then a running `sekisho run`'s proxy
    (`SEKISHO_RUN_URL` and `SEKISHO_RUN_KEY`, Task 7); then the store,
    refreshing under the lock (Global Constraints).

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-cli/tests/sign_in.rs
#[test] fn server_urls_are_https_or_loopback() {
    // ok: https://s.example.com, http://127.0.0.1:8080, http://[::1]:1, http://localhost:9;
    // refused: http://s.example.com, ftp://x, https://u:p@x, https://x/?q, https://x/#f
}
#[tokio::test] async fn redirects_are_never_followed() {
    // a server answering 302 to another origin: the CLI errors naming 302, and the other origin saw no request
}
#[tokio::test] async fn the_device_flow_signs_in() {
    // testkit server + FakeDex: login_device shows the user code, the test approves it, tokens land in a MemoryStore
}
#[tokio::test] async fn the_browser_flow_checks_state() {
    // a callback with the wrong state is refused; the right one stores tokens
}
#[tokio::test] async fn an_access_token_is_reused_until_near_expiry() {
    // two token::current calls 1 s apart make one refresh at most; at expiry - 4 min it refreshes
}
#[tokio::test] async fn concurrent_refreshes_use_the_token_once() {
    // 8 tasks call token::current at once with an expired access token: one refresh reaches the server,
    // all get the same new token, and the session is still alive afterwards
}
#[tokio::test] async fn sekisho_key_wins_and_needs_no_config() {
    // SEKISHO_URL + SEKISHO_KEY set, no config dir: Credential::Key, no store touched
}
#[tokio::test] async fn logout_revokes_and_forgets() {
    // after logout the refresh token is refused by /oauth/token and the store is empty
}
#[test] fn tokens_never_reach_logs_or_errors() {
    // every error path of login/token/server formatted with {:?} and {} holds no token text
}

// crates/sekisho-cli/src/credentials.rs (unit tests, on keyring_core::mock's store)
#[test] fn tokens_are_saved_in_one_write() {
    // save() makes one set_secret call holding access, expiry and refresh; load() reads them back;
    // a mock error on that write leaves the previous Tokens readable whole
}
#[test] fn no_keyring_falls_back_to_memory() {
    // the mock answers NoStorageAccess (Windows' ERROR_NO_SUCH_LOGON_SESSION), then NoDefaultStore:
    // open_store() gives a MemoryStore and the no-keyring flag; nothing is an error
}
#[cfg(windows)]
#[test] fn windows_entries_stay_on_this_machine() {
    // on the real Credential Manager, a test origin: save(), then the entry's attributes read
    // persistence "Local" and target_name "sekisho:<origin>"; the blob is UTF-8 and under 2,560 bytes
    // with a 1,000-character access token; delete() removes it
}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-cli`
Expected: compile errors (the crate doesn't exist).

- [x] **Step 3: Implement**

`login` opens the browser with `open` unless `--no-browser`, prints the
link and code on stderr either way, and waits at most 10 minutes. It
saves the server URL and the person's email (from `GET /api/v1/me`) to
the config, the tokens to the store. A failed keyring save is a warning
naming D195's fallbacks, not an error. `logout` posts the refresh token to
`/oauth/revoke` and deletes the store's entry even if the revoke fails.
`token` prints the credential's secret and a newline to stdout, nothing
else. All tokens for an origin are one keyring entry written in one
`set_secret` (D213): Windows caps a credential at 2,560 bytes, and
`set_password` would spend two bytes a character, so write UTF-8 bytes,
never UTF-16. Pass the Windows modifiers only on Windows: the other
stores refuse modifiers they don't know. Call `keyring::Entry::store_status()`
before `keyring_core::Entry::new_with_modifiers`: that first call is what
sets keyring-core's default store to the platform's. When `open_store()` finds no
keyring, `login` says where tokens can't be kept (naming SSH, services
or a headless Linux) and points to `sekisho run` and `SEKISHO_KEY`.

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-cli && cargo clippy -p sekisho-cli --all-targets -- -D warnings`
Expected: PASS, no warnings. Then by hand on this Windows machine:
`cargo run -p sekisho-server -- login http://127.0.0.1:<port>` against a
local `serve`; `cmdkey /list` shows one `sekisho:` entry with "Local
machine persistence"; `sekisho token`; then `sekisho logout`, after which
`cmdkey` lists none. `refresh.lock` is under `%LOCALAPPDATA%\sekisho`.

- [x] **Step 5: Docs**

Write the pages listed in **Files** from the code as built.

*As built (2026-11-19):* `Server` is hyper 1 with hyper-rustls (ring, the
platform verifier), not reqwest, which is plain HTTP here (D178); the
refresh lock is std's `File::lock`, not `fs4`; `linux-keyutils-keyring-store`
1.0.0 is a direct Linux-only dependency (keyring doesn't re-export its
stores); `KeyringStore` builds entries from a store handle
(`CredentialStore::build`), so tests use `keyring_core::mock` without the
global default; `open_store_from(candidates, windows)` probes each store
(the platform's, then keyutils on Linux) with a read of `sekisho/sekisho-probe`.
The credential's account is `ServerUrl::key()`, the URL without a trailing
slash. `login` refuses before signing in when no keyring answers; the
browser flow checks `iss` against the metadata issuer as well as `state`.
`token::current_with(server, store, sources, lock, now)` takes `Sources`
(`SEKISHO_KEY`, `SEKISHO_RUN_URL`/`SEKISHO_RUN_KEY`) and a clock;
`token::from_run` expects Task 7's proxy to answer `GET /token` with
`{"token"}` to `Authorization: Bearer <run secret>`. `commands::{login,
logout, token}` are what `main.rs` calls, before the server's logging
starts. `proc-macro-crate` pinned to 3.4.0 (3.5.0's toml_edit 0.25.19 was
13 days old). Extra tests: `windows_keeps_the_lock_off_the_roaming_profile`,
`errors_never_hold_the_stored_bytes`, config tests. The Makefile's `--help`
check and the Linux testing pages list the three new commands. Verified:
`cargo test -p sekisho-cli` 18 passed (Windows); unit tests 7/7 on Linux
(`rust:1.99.1-slim-trixie`, offline, vendored); workspace 643 passed;
clippy clean; by hand on Windows: `login --no-browser` then `cmdkey /list`
showed `sekisho:http://127.0.0.1:18080`, *Local machine persistence*;
`token`, `logout` (no entry left), `refresh.lock` under
`%LOCALAPPDATA%\sekisho`. Not run: macOS Keychain, Secret Service,
keyutils on a real Linux session, the device flow by hand.

- [x] **Step 6: Pin and commit** (`93a16d9`)

Run `pin-versions.sh --lock --since HEAD`, apply any pins, then:

```bash
git add Cargo.toml Cargo.lock crates/sekisho-cli crates/sekisho-server/Cargo.toml crates/sekisho-server/src/main.rs docs/cli.md docs/README.md docs/people-and-sign-in.md docs/running.md
git commit -m "feat(cli): sekisho login, logout and token"
```

### Task 2: What the server delivers

**Files:**
- Create: `crates/sekisho-core/src/delivery.rs` (the document's types,
  shared by server and CLI), `crates/sekisho-server/src/api/delivery.rs`,
  `crates/sekisho-server/src/api/package_registries.rs`,
  `crates/sekisho-server/src/api/check.rs`,
  `crates/sekisho-store/migrations/0014_package_registries.sql`
- Modify: `crates/sekisho-server/src/api/mod.rs` (routes),
  `crates/sekisho-server/src/auth.rs` (a caller that is a person or an
  environment key), `crates/sekisho-server/src/api/me.rs`
  (`GET /api/v1/me/spend`), `crates/sekisho-server/src/config.rs`
  (`SEKISHO_GATEWAY_URL`), `crates/sekisho-store/src/install.rs`
  (registries), `crates/sekisho-store/src/environments.rs` (the blob
  set an environment delivers)
- Test: `crates/sekisho-server/tests/delivery.rs`
- Docs: `docs/environments-and-keys.md` (a new section "What `sekisho
  use` reads": the delivery document's fields, who may read it, blobs;
  remove "Nothing reaches coding tools yet" and say what does now);
  `docs/api.md` (routes table: the delivery, blob, spend, package
  registries and reference-check routes; who may call them: a key now
  reaches these four `me` routes); `docs/running.md`
  (`SEKISHO_GATEWAY_URL`); `docs/catalogs.md` (package registries, and
  that machines fetch skills, plugins and prompts from Sekisho);
  `docs/budgets-and-spend.md` (`GET /api/v1/me/spend`)

**Interfaces:**
- Produces (`sekisho_core::delivery`), serde, snake_case:
  - `Delivery { environment, notice, revision: String (SHA-256 of the
    document without this field), gateway_url: String
    ("<SEKISHO_GATEWAY_URL>/env/<name>"), models: Vec<DeliveredModel {
    name, apis: Vec<ClientApi> }>, defaults: Defaults { anthropic,
    openai, gemini, small: Option<String> }, mcp: Option<McpEndpoint {
    url, client_id: Option<String> }> (always None until plan 5),
    entries: Vec<DeliveredEntry>, quarantined: Vec<EntryAddress>,
    registries: Registries { npm: Option<String>, python: Option<String>
    } }`;
  - `DeliveredEntry { kind, source, name, commit, digest, applied_at,
    tools: Option<Vec<String>>, spec: sekisho_catalog::model::EntrySpec,
    files: Vec<DeliveredFile { path, sha256, size, executable }> }`;
    toolkits never appear (plan 3's `environment_catalog` already merges
    them).
- Routes:
  - `GET /api/v1/me/environments/{name}/delivery`;
  - `GET /api/v1/me/environments/{name}/blobs/{sha256}`
    (`application/octet-stream`, `Cache-Control: private, max-age=31536000,
    immutable`);
  - `GET /api/v1/me/spend` (a person: the budgets that count them, the
    environments they may use and their keys, each `{scope, name,
    limit_usd, spent_usd, resets_at}`; a key: its own and its
    environment's);
  - `GET`, `PUT /api/v1/package-registries` (admins; `{npm, python}`,
    each `https://` or `null`);
  - `POST /api/v1/check/references` (any person or key;
    `{references: [{kind, reference}]}` → `[{kind, reference, source,
    name}]` or `{…, error}`).

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-server/tests/delivery.rs
#[tokio::test] async fn delivery_carries_models_defaults_and_entries() {
    // an environment with two models, an anthropic default, a small model, a skill, a plugin and a toolkit:
    // models with the client APIs reaching each; defaults as effective_default_models; each entry once
}
#[tokio::test] async fn delivery_is_only_for_those_who_may_use_it() {
    // a person outside the access groups and a missing environment get the same 404; a key of another environment: 404;
    // a key of this environment: 200; an admin outside the groups: 404
}
#[tokio::test] async fn blobs_are_only_what_the_environment_delivers() {
    // a listed skill's file: 200 and the bytes; a file of an entry in another environment: 404;
    // after quarantining the skill: 404; an unknown sha256: 404; not 64 lowercase hex: 404
}
#[tokio::test] async fn quarantined_entries_are_listed_for_removal() {}
#[tokio::test] async fn the_revision_changes_when_anything_delivered_changes() {
    // a model added, an apply, a quarantine, a registry change: each changes revision; nothing else does
}
#[tokio::test] async fn package_registries_are_https_and_reach_the_delivery() {}
#[tokio::test] async fn references_are_checked_for_anyone_signed_in() {
    // "pdf" ok with its source; "nope" not found; a bare name in two sources: ambiguous with both; no credential: 401
}
#[tokio::test] async fn people_see_the_spend_that_counts_them() {}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test delivery`
Expected: compile errors.

- [x] **Step 3: Implement**

The blob route checks the hash is in the set of files of the
environment's delivered, unquarantined entries' applied revisions (one
query) before `Store::blob`. The key caller reuses the auth cache's key
lookup (plan 1) and needs the key `active`. Migration 0014 adds
`npm_registry` and `python_registry` to the install settings, with a
`ChangeKind::Environments` notice on change.

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-server --test delivery && cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [x] **Step 5: Docs**

Write the pages listed in **Files** from the code as built.

*As built (2026-11-20):* the types are `sekisho_catalog::delivery`
(`Delivery`, `DeliveredModel`, `Defaults`, `McpEndpoint`,
`DeliveredEntry`, `DeliveredFile`, `EntryAddress`, `Registries`), not
`sekisho_core::delivery`: they hold `EntrySpec`, and sekisho-catalog
depends on sekisho-core. `Delivery::seal()` sets `revision` from
`compute_revision()` (SHA-256 of the canonical JSON without `revision`);
sekisho-catalog gains `time`. `ClientApi` derives serde (snake_case, as
`as_str`). No migration 0014: the registries are `install_settings` rows
(`Store::package_registries`, `set_package_registries`, `PackageRegistries`).
New store functions: `revisions(ids)` (with files, two queries),
`blob_in(revisions, sha256)` (lowercase only), `resolve_key`,
`environment_models`, `budgets_counting`. `auth::Principal` is
`Person(Box<Caller>)` or `Key {id, environment, owner}`, behind
`require_person_or_key`; the key is read with `Store::find_key` on every
request, not from the auth cache, so a new key works at once (an inactive
one is 401 with the reason). Spend answers carry `environment` and `key`
too. `check/references` takes at most 1,000. `Settings.gateway_url`
(`SEKISHO_GATEWAY_URL`, trailing slash trimmed, else the public URL); both
test harnesses set it. Docs: also `docs/README.md`'s index line.

- [x] **Step 6: Commit** (`c7229ea`)

```bash
git add Cargo.lock crates/sekisho-catalog crates/sekisho-core crates/sekisho-server crates/sekisho-store crates/sekisho-cli/tests/common/mod.rs docs/README.md docs/environments-and-keys.md docs/api.md docs/running.md docs/catalogs.md docs/budgets-and-spend.md
git commit -m "feat(server): delivery documents, blobs, package registries and reference checks"
```

### Task 3: env list and keys

**Files:**
- Create: `crates/sekisho-cli/src/commands/env.rs`,
  `crates/sekisho-cli/src/commands/keys.rs`
- Modify: `crates/sekisho-server/src/main.rs` (`env list`, `keys list`,
  `keys create`, `keys suspend|resume|revoke`)
- Test: `crates/sekisho-cli/tests/env_and_keys.rs`
- Docs: `docs/cli.md` (both commands, their table and `--json` output);
  `docs/environments-and-keys.md` (making a key with `sekisho keys
  create`, beside curl)

**Interfaces:**
- `sekisho env list [--json]`: name, description, models, and `*` beside
  each environment installed in the folder (from `.sekisho/lock.json`),
  with the tools that take their models from it (D216).
- `sekisho keys list [--env <env>] [--json]`; `sekisho keys create <env>
  --name <name> [--expires <RFC 3339 date or 30d>]` prints the token once
  on stdout, with a warning on stderr that it isn't stored; `sekisho keys
  suspend|resume|revoke <name or id> [--env <env>]` (a name must match one
  non-revoked key).

- [x] **Step 1: Write the failing tests** (`env_list_shows_what_i_may_use`,
  `a_key_is_shown_once_and_never_stored`, `a_key_name_must_be_unique`,
  `expiry_accepts_days_or_a_date`).
- [x] **Step 2: Run them to see them fail** (`cargo test -p sekisho-cli --test env_and_keys`).
- [x] **Step 3: Implement** over the `me` routes.
- [x] **Step 4: Run the tests** and clippy.
- [x] **Step 5: Docs** as listed.

*As built (2026-11-20):* `commands::{env_list, keys_list, keys_create,
keys_act, KeyAction}` run on `commands::Context {vars, dirs, store,
folder, now}` and return their stdout; `commands::run_here` runs one on
the process's variables, folders and keyring. The lock is read by a new
`install::lock::installed` (only `environments` and `models` at its top;
Task 4 extends this module). With `SEKISHO_KEY` set both commands exit 4.
The client's 422 errors now carry Sekisho's field messages. `--expires`
takes `<n>d` (1–36,500), a date (midnight UTC) or an RFC 3339 time.
`output::{table, json}` helpers. The Makefile's `--help` check and the
Linux testing pages list `env` and `keys`. Key names are unique per
environment across everyone (0001), so `cli.md` says so.

- [x] **Step 6: Commit** (`8264958`)

```bash
git add Makefile crates/sekisho-cli crates/sekisho-server/src/main.rs docs/cli.md docs/environments-and-keys.md docs/testing-on-linux.md docs/testing-on-linux-by-hand.md
git commit -m "feat(cli): sekisho env list and sekisho keys"
```

### Task 3b: Install-wide names for skills and local MCP servers

Added 2026-11-21 for the user's D217, before Task 4 builds on it.

**Files:**
- Create: `crates/sekisho-store/src/catalog/holders.rs` (the advisory
  lock and `holder(tx, kind, name, except_source) -> Option<SourceName>`)
- Modify: `crates/sekisho-store/src/catalog/{mod.rs,syncs.rs}`
  (`record_sync` refuses beside the toolkit binding; `apply_source`
  checks again and refuses the entry's new version, keeping its last),
  `crates/sekisho-e2e/tests/catalogs.rs` and the mock's catalog fixtures
  (skill names unique per run, since the stack keeps earlier runs'
  sources)
- Test: `crates/sekisho-store/tests/catalog.rs`
- Docs: `docs/catalogs.md` (names: skills and local MCP servers unique
  across the install, the refusal's text, and why).

**Interfaces:** `Refusal { path, kind, name, reason }` as today; the
reason names the holding source and never quotes file content.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-store/tests/catalog.rs
#[tokio::test] async fn two_sources_cannot_hold_one_skill_name() {
    // a applies skill "deploy"; b's sync refuses its "deploy" naming a; b's other entries are recorded
}
#[tokio::test] async fn a_local_server_name_is_unique_but_a_remote_one_is_not() {
    // two remote "github" servers in two sources: both kept; two local "fetch": the second refused;
    // a remote and a local of one name: both kept
}
#[tokio::test] async fn a_server_turned_local_is_checked() {
    // b's remote "fetch" becomes local in b's next sync while a holds local "fetch": that version refused, the remote one kept
}
#[tokio::test] async fn the_first_applied_keeps_the_name() {
    // a and b both record "deploy" before either applies (b's first sync applies itself first): a's apply refuses it
}
#[tokio::test] async fn concurrent_applies_keep_one_holder() { /* two applies at once: exactly one holds the name */ }
#[tokio::test] async fn a_freed_name_can_be_taken() {
    // deleting a's source frees "deploy"; b's next sync records it
}
#[tokio::test] async fn a_source_resyncing_its_own_skill_is_not_a_clash() {}
```

- [x] **Step 2: Run them to see them fail** (`cargo test -p sekisho-store --test catalog`).
- [x] **Step 3: Implement**: `pg_advisory_xact_lock` on one fixed key
  for every sync record and apply; the holder query joins
  `catalog_entries` to their applied revision and, for MCP servers, the
  revision's runtime; refused entries go through the existing
  `found.refused` path so the report, `missing` and apply treat them as
  today.
- [x] **Step 4: Run the tests**, the workspace and clippy, then e2e
  (`make e2e` in WSL, or the by-hand steps) for the catalog tests.
- [x] **Step 5: Docs** as listed.

*As built (2026-11-21):* `sekisho_store::catalog::holders` (`lock`, the
advisory key `SEKINAME`; `unique_kind`; `refusal`). `record_sync` takes
the lock when a sync found entries and refuses before storing; `apply_in`
re-checks each entry it would move to a newer revision, leaving a refused
one as it was, and `Applied` (with the apply API's answer) gained
`refused`. No migration. Five older tests that named one skill in two
sources to test bare-name ambiguity now use remote MCP servers or
prompts; the delivery tests' `world()` gives source `other` plugin `fmt`
(`pay` writes `fmt@team`); the e2e catalog tests name skills and local
servers per run. Store catalog 32/32; e2e catalogs 8/8 twice on one
stack (image built offline from vendored crates).

- [x] **Step 6: Commit** (`0b07609`)

```bash
git add crates/sekisho-store crates/sekisho-server crates/sekisho-e2e docs/catalogs.md
git commit -m "feat(store): skills and local MCP servers have names unique across the install"
```

### Task 4: The install engine

**Files:**
- Create: `crates/sekisho-cli/src/install/mod.rs`, `install/scope.rs`
  (project or global roots, honouring each tool's home variable),
  `install/plan.rs` (writes and the diff), `install/files.rs` (checks and
  atomic writes), `install/merge.rs` (keys in JSON, JSON with comments,
  TOML through `toml_edit`), `install/lock.rs`, `install/exclude.rs`
  (`.git/info/exclude`), `crates/sekisho-cli/src/adapters/mod.rs` (the
  trait, and a test adapter)
- Modify: `Cargo.toml` (`toml_edit`, `similar`)
- Test: `crates/sekisho-cli/tests/install.rs`
- Docs: none yet: no adapter is wired to `use` until Task 6, which
  documents the engine's behaviour with the command.

**Interfaces:**
- `adapters::Adapter` (object-safe):
  - `fn tool(&self) -> Tool` (`ClaudeCode`, `Codex`, `GeminiCli`,
    `OpenCode`, `CopilotCli`, `Pi`, `QwenCode`, `KiloCli`; `as_str()`
    `claude-code`, `codex`, `gemini-cli`, `opencode`, `copilot-cli`, `pi`,
    `qwen-code`, `kilo-cli`);
  - `fn detect(&self, scope: &Scope) -> bool` (its folder exists, or its
    program is on `PATH`);
  - `fn render(&self, d: &Delivery, ctx: &RenderContext) ->
    Result<Rendered, AdapterError>`, pure: no I/O. `RenderContext` holds
    the scope, the environment's local server launches (Task 5), the
    plugin names (D204), `models: bool` (whether this environment is the
    tool's model environment; when false the adapter renders no model
    settings and no `RunSpec`, D216) and `sekisho`'s own path as the
    user would type it (`sekisho` when it is on `PATH`, else its
    absolute path);
  - `Rendered { files: Vec<FileWrite { root: Root, path: RelPath,
    content: Vec<u8>, executable: bool }>, keys: Vec<KeyWrite { root,
    file: RelPath, format: Format (Json, Jsonc, Toml), key: Vec<String>,
    value: serde_json::Value }>, skipped: Vec<Skipped { what, why }>,
    run: Option<RunSpec> }`;
  - `fn unmanaged(&self, scope: &Scope, locks: &[&Lock]) ->
    Vec<UnmanagedItem>` (D211, used by Task 10; both scopes' locks, so
    the other scope's install is never unmanaged, D214);
  - `fn layering(&self) -> Layering` (D214): for each `ContentKind`
    (`Models`, `McpServers`, `Skills`, `Prompts`, `Plugins`), `Layer {
    both_load: bool, same_name_wins: Option<ScopeKind> }`, where
    `ScopeKind::{Project, Global}` and `None` means "not by name" (for
    example plugins in separately named marketplaces). Recorded from the
    tool's docs or source in each adapter task's Step 1.
- `install::install(d: &Delivery, adapters: &[&dyn Adapter], scope,
  options: Options { dry_run, yes, force, models }, fetch: &dyn Fn(&str)
  -> Result<Vec<u8>>) -> Result<Report>` (one environment, added to or
  updated in the scope's lock beside the others, D215);
  `install::uninstall(scope, envs: Option<&[EnvName]>, tools, options)
  -> Result<Report>`; `InstallError::Clash(Vec<Clash { tool, kind,
  name, path_or_key, held_by: EnvName }>)` (D216); `Report { items:
  Vec<Item { tool, sign: Added | Updated | Removed | Kept, what }>,
  warnings, models: Vec<(Tool, EnvName)>, layered: Vec<Layered { tool,
  other_env, kind, name, used: ScopeKind }> }`; `models` is each tool's
  model environment after the change; `layered` comes from the other
  scope's lock and the adapter's `layering`, one list per environment
  there that this scope doesn't also hold for the tool, empty when
  that scope holds nothing else (D214).
- `Root::{Project, ToolHome(Tool), SekishoConfig}`; `RelPath::parse`
  refuses empty, absolute, `..`, backslashes and NUL, and on Windows
  `:`, reserved names (`CON`, `NUL`, …) and trailing dots or spaces.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-cli/tests/install.rs  (a test adapter writing whole files and JSON/TOML keys)
#[test] fn a_first_install_writes_files_keys_and_the_lock() {}
#[test] fn paths_cannot_leave_the_root() { /* "../x", "/etc/x", "a/../../x", "a\\b", "C:x" on Windows */ }
#[cfg(unix)] #[test] fn symlinks_are_never_written_through() {
    // .claude -> /tmp/elsewhere: refused before any write; a symlinked file target: refused
}
#[test] fn a_changed_file_stops_the_install() { /* fetch returns other bytes: nothing written, old lock kept */ }
#[test] fn hidden_characters_stop_the_install() { /* U+202E in a skill: refused; U+200B: written, listed as a warning */ }
#[test] fn the_users_files_and_keys_are_asked_about() {
    // an existing .mcp.json key with another value: refused without a terminal (exit 3), written with yes;
    // identical content: adopted silently
}
#[test] fn comments_and_other_keys_survive_a_toml_merge() {}
#[test] fn entries_that_left_are_removed() {}
#[test] fn quarantined_entries_are_removed() { /* the delivery's quarantined list removes that entry's files and keys */ }
#[test] fn an_edited_file_is_kept_and_reported() { /* sign Kept, unless force */ }
#[test] fn a_file_two_tools_share_goes_with_the_last() { /* D201 */ }
#[test] fn dry_run_writes_nothing_and_shows_the_same_items() {}
#[test] fn a_second_environment_adds_its_content() {
    // D215: env a then env b in one folder: both's skills and MCP servers written, a's files untouched,
    // one lock holding both
}
#[test] fn a_clash_between_environments_is_refused() {
    // D216: b delivers prompt "deploy" with other content than a's, or the same .mcp.json key with another value
    // (skills and local servers can't clash between entries since D217; a plugin's translated skill still can):
    // exit 3 naming "deploy" and "a", nothing of b written, the lock unchanged; then a re-use of a that brings a
    // clash with b stops the same way and leaves a at its revision
}
#[test] fn the_same_entry_in_two_environments_is_shared() {
    // same entry and digest in a and b: written once, counted for both; uninstall a keeps it, uninstall b removes it
}
#[test] fn the_same_entry_at_another_digest_is_updated() {
    // D219: a installed with skill "deploy" at digest X; b delivers it at Y: written at Y, counted for both,
    // listed as updated, no clash
}
#[test] fn uninstalling_one_environment_keeps_the_others() {}
#[test] fn models_come_from_one_environment_per_tool() {
    // first installed wins; use b --models moves them (a's model keys replaced by b's, a's other content kept);
    // uninstall of the model environment hands models to the earliest left; none left: model keys removed
}
#[test] fn a_global_install_of_another_environment_is_reported() {
    // D214: global lock holds env b with skill "deploy" and MCP server "db"; project use of env a with
    // skill "deploy": nothing global is touched or refused, and Report.layered lists "deploy" (used: as the
    // test adapter's layering says) and "db" (added from b); same env in both scopes: layered is empty
}
#[test] fn uninstall_removes_everything_it_wrote_and_nothing_else() {}
#[test] fn the_exclude_block_lists_what_was_written() { /* D206; no .git: no block */ }
#[test] fn a_failed_write_leaves_the_previous_install() {}
```

- [x] **Step 2: Run them to see them fail** (`cargo test -p sekisho-cli --test install`).
- [x] **Step 3: Implement**

Order: fetch every blob and check hash, size and characters; render
every adapter; check every path; read the lock and the disk; build the
item list; check it against every other environment in the lock and
stop on a clash (D216), `--dry-run` included, which lists the clashes;
stop here for `--dry-run`; ask about the user's files and keys; write
files (temporary file plus rename), then shared files
through one read-merge-write each, re-reading just before the rename
and merging again if the file changed meanwhile (an editor's save is
kept, as ACH learned); remove what left (a file or key another
environment still delivers stays, with this environment taken off its
count); write the lock last. The project root is the current folder
(`--dir` to choose); its `.sekisho/` holds the lock and Claude Code's
marketplaces. On Windows, symlinks are checked with
`symlink_metadata` too (junctions included).

- [x] **Step 4: Run the tests** and clippy, then on Linux:
  `make unix` (the symlink tests).

*As built (2026-11-21):* `adapters::{Tool, ContentKind, ScopeKind,
Layer, Layering, Root, RelPath, Format, Origin, FileWrite, KeyWrite,
Skipped, RunSpec, Rendered, RenderContext, AdapterError, UnmanagedItem,
Adapter, TestAdapter}`; `install::{install, uninstall, Options, Report,
Item, Sign, Layered, Clash, InstallError, Fetch, Scope, ToolHomes}` with
`scope`, `lock` (`Lock`, `EnvLock`, `ToolLock`, `FileLock`, `KeyLock`;
Task 3's `installed` reader unchanged), `files` (`check_no_links`,
`write_atomic`, `Journal`), `merge` (`get`, `set`, `remove`), `exclude`
(`update`) and the private `plan`. Differences from the brief, each a
ledger ruling: `FileWrite`/`KeyWrite` carry an `origin`;
`RenderContext` carries the checked `blobs` (launches wait for Task 5);
`Options` gains `sekisho`; the user's own content gives
`InstallError::NeedsConsent` for `use` to ask about; the lock keeps every
environment's model settings and `RunSpec` per tool, so `uninstall`
hands models over offline; no `Adapter::ignored` (the exclude block
lists every project file the lock holds); new dependency `jsonc-parser`
0.34.0 (`cst`, `serde_json`) for JSON and JSON with comments; `bstr`
pinned 1.13.1. `make unix` and the Linux testing pages list the two
Unix-only install tests. Windows 21/21, Linux 23/23 (offline Docker).

- [x] **Step 5: Pin and commit** (`ea7a365`)

```bash
git add Cargo.toml Cargo.lock Makefile crates/sekisho-cli docs/testing-on-linux.md docs/testing-on-linux-by-hand.md
git commit -m "feat(cli): the install engine: checked files, merged keys, the lock and the diff"
```

### Task 5: Local MCP servers on machines

**Files:**
- Create: `crates/sekisho-cli/src/install/launch.rs`
- Test: `crates/sekisho-cli/tests/launch.rs`
- Docs: `docs/catalogs.md` (how a local server is started on machines:
  the cutoff per runner, registries, configuration values from the
  person's environment variables, and the runners without a cutoff)

**Interfaces:**
- `launch::local_servers(d: &Delivery) -> (Vec<LocalServer>,
  Vec<Warning>)`: one per local MCP server entry (Obot's `npx`, `uvx`,
  `containerized` runtimes) and per plugin MCP server outside Claude
  Code (which runs plugins' servers itself); `LocalServer { name,
  command, args, env: Vec<(String, EnvValue)>, applied_at }` with
  `EnvValue::{Literal(String), FromUser(String)}` (a configuration field
  the person sets in their own environment, written in each tool's
  reference syntax, `${VAR}` or `{env:VAR}`); remote MCP servers wait for
  plan 5's endpoint.
- The cutoff (D200), the registries (D199) and `docker run --rm -i
  <image>@<digest>` for containers (never a tag).

- [x] **Step 1: Verify each runner's cutoff option** in its own docs or
  source at a version at least 14 days old: npm's `--before` (also for
  `npm exec`), uv's `--exclude-newer` (RFC 3339 accepted), pip's
  `--uploaded-prior-to` and the pip that `pipx run` uses, and that
  `bunx`, `pnpm dlx` and `yarn dlx` have only relative ages. Record each
  in an *As built* note with its version.
- [x] **Step 2: Write the failing tests** (`npx_gets_the_applied_time`,
  `uvx_gets_exclude_newer`, `runners_without_a_cutoff_warn_once`,
  `registries_reach_each_server`, `images_run_by_digest_only`,
  `config_values_come_from_the_persons_environment`,
  `sensitive_values_are_never_written`).
- [x] **Step 3: Run them to see them fail.**
- [x] **Step 4: Implement.**
- [x] **Step 5: Run the tests** and clippy.
- [x] **Step 6: Docs** as listed.


*As built (2026-11-21):* Step 1's facts, each at a release at least 14
days old: npm 12.2.2's `before`, which `npm exec` and `npx` pass to
pacote and Arborist; uv 0.13.7's `--exclude-newer` on `uv tool run` and
`uvx` (RFC 3339), and `UV_DEFAULT_INDEX` replacing the deprecated
`UV_INDEX_URL`; pip 26.0's `--uploaded-prior-to` (so
`PIP_UPLOADED_PRIOR_TO`); pipx 1.18.16, whose default uv backend refuses
`--uploaded-prior-to` in `--pip-args` but passes `UV_EXCLUDE_NEWER`
through, so `pipx run` gets both variables instead (D200 amended);
`bunx`, `pnpm dlx` and `yarn dlx` with relative ages only.
`install::launch::{local_servers, pinned, no_cutoff_warning, LocalServer,
EnvValue::{Literal, FromUser { name, required }}, Pinned}`;
`RenderContext::local_servers`. Catalog servers only: plugin servers
outside Claude Code come from the plugin's own `.mcp.json` in Tasks 7–9,
through `pinned`. Containers with a port, or without a digest, aren't
started (a warning each); Docker Hub images as `docker.io/…@<digest>`.
An eighth test, `a_local_server_reaches_the_tools_config`, checks the
engine and test adapter end to end.

- [x] **Step 7: Commit** (`5d9737d`)

```bash
git add crates/sekisho-cli docs/catalogs.md
git commit -m "feat(cli): local MCP servers with publish-time cutoffs and package registries"
```

### Task 6: Claude Code, and `use`, `uninstall`

**Files:**
- Create: `crates/sekisho-cli/src/adapters/claude_code.rs`,
  `crates/sekisho-cli/src/commands/use_.rs`,
  `crates/sekisho-cli/src/commands/uninstall.rs`
- Modify: `crates/sekisho-server/src/main.rs` (`use`, `uninstall`)
- Test: `crates/sekisho-cli/tests/claude_code.rs`,
  `crates/sekisho-cli/tests/no_tokens.rs`
- Docs: `docs/cli.md` (`use` and `uninstall`: targets, `--global`,
  `--dry-run`, `--yes`, `--force`, `--dir`; the `+ ~ - !` list; what
  happens to files you own; the lock file; several environments in one
  folder: they add up, each tool's models come from one (`--models`),
  and a name two environments deliver differently refuses the install;
  a project install beside a global one, and what each tool takes from
  which;
  what Claude Code gets and where, with the warning that a committed
  `.claude/settings.json` setting the same keys wins for teammates);
  `docs/environments-and-keys.md` (the default models now reach tools);
  `README.md` (status)

**What it writes** (D193; project paths, `--global` under
`$CLAUDE_CONFIG_DIR` or `~/.claude`, and `~/.claude.json` for user MCP
servers):
- `.claude/settings.local.json` keys: `apiKeyHelper` (`"<sekisho> token"`),
  `model`, `env.ANTHROPIC_BASE_URL` (`<gateway_url>/anthropic`), the
  model variables of D193, `env.CLAUDE_CODE_API_KEY_HELPER_TTL_MS`;
  only from Claude Code's model environment (D216), and only when it
  has an `anthropic` default (else skipped: "the environment has no
  model the Anthropic API reaches");
- local MCP servers in `.mcp.json` `mcpServers.<name>` (`command`,
  `args`, `env`; values from the person as `${VAR}`), and
  `enabledMcpjsonServers` for those names in
  `.claude/settings.local.json`; from plan 5, the environment's endpoint
  as `mcpServers.sekisho-<env>` (`type: http`, `url`,
  `oauth.clientId`; D216);
- skills in `.claude/skills/<name>/`;
- prompts in `.claude/commands/<name>.md`;
- plugins in the environment's marketplace `.sekisho/claude-plugins/<env>/`
  (`.claude-plugin/marketplace.json` named `sekisho-<env>`, each plugin
  under `plugins/<name>/`), `extraKnownMarketplaces.sekisho-<env>` with a
  directory source, and `enabledPlugins["<name>@sekisho-<env>"]: true`.

**Its `layering`** (D214; from Claude Code's `settings`, `mcp` and
`skills` docs, read 2026-11-19): models from the project, since local
settings override user settings key by key and D193 writes every model
variable, so none falls through from a global install; MCP servers from
both, the project's on a name both define (local, then project, then
user scope); skills from both, the **global** one on a name both define
(personal over project); plugins from both, never by name (each
environment's marketplace is `sekisho-<env>`); prompts (`.claude/commands`)
from both, the winner of a shared name confirmed in Step 1.

- [x] **Step 1: Verify against Claude Code's docs** (`settings`,
  `settings-reference`, `env-vars`, `mcp`, `skills`, `plugin-marketplaces`,
  `plugins/marketplace-reference`) the directory source's JSON shape in
  `extraKnownMarketplaces`, that `enabledMcpjsonServers` applies from the
  local file, `CLAUDE_CODE_SUBAGENT_MODEL`'s precedence, whether `env`
  merges per variable across scopes, and the layering above (commands of
  the same name in `~/.claude/commands` and `.claude/commands`); record
  them.
- [x] **Step 2: Write the failing tests** (`claude_code_gets_models_and_the_helper`,
  `its_plugins_are_a_marketplace`, `no_anthropic_default_skips_models`,
  `a_global_install_honours_claude_config_dir`,
  `a_global_skill_of_the_same_name_is_named_as_winning` (D214: global env
  b and project env a both deliver skill `deploy`; `use`'s notice says
  the session runs b's), `a_second_environment_adds_no_model_settings`
  (D216: env b after env a writes its skills, MCP servers and its own
  marketplace, and no `apiKeyHelper`, `model` or `env` key; with
  `--models`, b's model keys replace a's), and in `no_tokens.rs`
  `no_tool_file_holds_a_token`: every adapter's render of a fixture
  delivery, made with a session token and with `SEKISHO_KEY` set, holds
  neither; it grows with each adapter task).
- [x] **Step 3: Run them to see them fail.**
- [x] **Step 4: Implement** the adapter and the commands: `sekisho use
  <env> [--target <tool>,…] [--models] [--global] [--dir <path>]
  [--dry-run] [--yes] [--force]`. Without `--target`, the detected
  tools; none detected is an error listing `--target` values. The
  notices (each tool's model environment when it changed or the folder
  holds several, D216; the other scope, D214) are printed after the
  list. `uninstall [<env>…]` removes the named environments from the
  folder (or `--global`), or every one when none is named.
- [x] **Step 5: Run the tests** and clippy; by hand, with Claude Code
  installed here: `sekisho use <env> --target claude-code` against a local
  `serve` and agentgateway, then `claude -p "say hi"`.
- [x] **Step 6: Docs** as listed.


*As built (2026-11-21):* `adapters::{ClaudeCode, all, on_path,
Tool::title}`; `commands::{use_, uninstall, use_notices, UseArgs,
UninstallArgs}`; `Context` gains `home`, `sekisho`, `caller()` (a key or a
person) and `scope()`. Step 1's facts are in the ledger; they confirm the
brief's layering, including global commands over project ones. Beyond the
brief, each a ledger ruling: `Root::UserHome` and
`ToolHomes::claude_json` (`~/.claude.json`, or in `$CLAUDE_CONFIG_DIR`);
array-item keys (`merge::item_key`) so each `enabledMcpjsonServers` approval
is Sekisho's alone; `Layered::here`; the `sekisho` path shown without
`\\?\`; optional MCP variables as `${VAR:-}`. By hand: `sekisho use` into a
scratch project from the e2e stack with an environment key, then
`claude -p "say hi"` (Claude Code 2.1.316) answered through
`/env/<env>/anthropic/v1/messages`; run from inside the Claude desktop
app's shell it needs a clean environment. The Makefile's `--help` check,
the Linux pages and `docs/README.md` list `use` and `uninstall`.

- [x] **Step 7: Commit** (`c9bd6bb`)

```bash
git add Makefile crates/sekisho-cli crates/sekisho-server/src/main.rs docs/cli.md docs/environments-and-keys.md docs/README.md docs/testing-on-linux.md docs/testing-on-linux-by-hand.md README.md
git commit -m "feat(cli): sekisho use and uninstall, with Claude Code"
```

### Task 7: `sekisho run`, Gemini CLI and Qwen Code

**Files:**
- Create: `crates/sekisho-cli/src/run.rs` (the proxy and the child),
  `crates/sekisho-cli/src/adapters/gemini_cli.rs`,
  `crates/sekisho-cli/src/adapters/qwen_code.rs`
- Modify: `crates/sekisho-server/src/main.rs` (`run`),
  `crates/sekisho-cli/src/token.rs` (the run's token)
- Test: `crates/sekisho-cli/tests/run.rs`,
  `crates/sekisho-cli/tests/gemini_and_qwen.rs`
- Docs: `docs/cli.md` (`sekisho run`, which tools need it and why; what
  each of the two tools gets); `docs/gateway.md` (tools set up by
  `sekisho use`; remove "isn't built yet")

**Interfaces:**
- `run::run(tool, args, scope) -> Result<ExitCode>`: reads the lock for
  the folder's (or global) install, finds the tool's `RunSpec { program,
  args, env }`, starts the proxy (D194) and the tool with stdin, stdout
  and stderr inherited, forwards Ctrl+C, and exits with its code.
- Gemini CLI (read at `acfb42d`, `packages/core/src/core/contentGenerator.ts`):
  `GOOGLE_GEMINI_BASE_URL` selects its gateway mode, which sends the key
  as `x-goog-api-key` (Bearer only for its own API-key and Vertex modes,
  through `GEMINI_API_KEY_AUTH_MECHANISM=bearer`). `run` sets
  `GOOGLE_GEMINI_BASE_URL=<SEKISHO_RUN_URL>/env/<env>/gemini` and
  `GEMINI_API_KEY=<secret>`; `use` writes `.gemini/settings.json`
  (`model.name` from the `gemini` default; `mcpServers` with `command`,
  `args`, `env`), skills in `.gemini/skills/`, prompts as TOML commands
  in `.gemini/commands/<name>.toml` (`description`, `prompt`, with
  `$ARGUMENTS` as `{{args}}`), plugins as Gemini extensions if Step 1
  confirms a project-level extension folder, else translated components.
  `--global` honours `GEMINI_CLI_HOME` as the parent of `.gemini/` (ACH's
  finding). Skipped, with the warning, when the environment has no
  `gemini` default.
- Qwen Code (read at `1de5c0b3`): `modelProviders` in
  `.qwen/settings.json` with `envKey`; `run` sets that variable to the
  secret and the provider's base URL to the proxy (D208's format);
  MCP servers, skills (`.qwen/skills/`) and commands as Gemini CLI's.

- [x] **Step 1: Verify against each tool's source at its pinned version**:
  Gemini CLI's settings keys (`model.name`, `mcpServers`, skills and
  commands folders, extensions at project level), whether its gateway
  mode sends `alt=sse` (D210), each tool's `layering` of user and
  project settings, MCP servers, skills and commands (D214), Qwen Code's
  `modelProviders` shape, how its
  base URL can come from the environment, and what it calls in the
  background. Record each.
- [x] **Step 2: Write the failing tests**

```rust
// crates/sekisho-cli/tests/run.rs
#[tokio::test] async fn the_proxy_needs_the_run_secret_and_stays_on_the_gateway() {
    // no secret, a wrong one, the path of an env not installed for the tool, a path outside /env/<name>/:
    // 401/404 and the gateway saw nothing; an env installed beside the model environment (D216) is reachable;
    // with the secret in Authorization, x-api-key or x-goog-api-key: the gateway gets Bearer <fresh token> and no other credential
}
#[tokio::test] async fn the_proxy_streams_and_never_follows_redirects() {}
#[tokio::test] async fn tokens_are_refreshed_for_a_long_run() { /* access expiry passes mid-run: the next request carries a new token */ }
#[tokio::test] async fn token_inside_a_run_asks_the_proxy() {}
#[tokio::test] async fn the_tools_exit_code_is_returned() {}
```

  and in `gemini_and_qwen.rs` each adapter's files and `RunSpec`.
- [x] **Step 3: Run them to see them fail.**
- [x] **Step 4: Implement** the proxy on hyper 1 (server on the loopback
  listener, client through the same TLS setup as Task 1), with no body
  buffering.
- [x] **Step 5: Run the tests** and clippy.
- [x] **Step 6: Docs** as listed.

*As built (2026-11-22):* Step 1's findings changed two things. Gemini
CLI at `acfb42d` refuses its `gateway` auth type outside ACP, so `use`
also writes `security.auth.selectedType` `gemini-api-key` (which reads
`GOOGLE_GEMINI_BASE_URL` too and sends `x-goog-api-key`). Neither tool
has a project folder for its own extensions, so plugins are taken apart
by the shared `adapters::translate` (skills, commands under
`commands/<plugin>/`, servers as `<plugin>-<server>`, hooks and agents
skipped). Prompts and plugin commands with `!{` or `@{` are skipped.
`commands::run_tool` never trusts the lock for what it
starts or where tokens go: `run::plan` reads only the model environment and
the installed ones; the program and variables come from `Adapter::run_spec`
of the delivery document fetched at start, and the gateway from
`run::gateways` of the same document. `RunSpec` values hold
`${SEKISHO_RUN_URL}`/`${SEKISHO_RUN_KEY}` placeholders. The proxy is axum
with a hyper client on `server::connector`. `QWEN_HOME` is the `.qwen`
folder. Tests: `run.rs` 7, `gemini_and_qwen.rs` 9, `run` unit tests 2.
Every ruling is in the ledger.

- [x] **Step 7: Commit** (`b28fc8a`)

```bash
git add crates/sekisho-cli crates/sekisho-server/src/main.rs docs/cli.md docs/gateway.md
git commit -m "feat(cli): sekisho run, with Gemini CLI and Qwen Code"
```

### Task 7b: Instructions (D220–D225)

Added 2026-11-22 for the user's D220, after Task 7 and before Tasks 8
and 9, which write each of their tools' instructions as they are built.
Research: `.private/research/instruction-files.md` (ACH `fc69e6c`, Obot
`1bdd468d5`, APM `6f1e56aae`; the tools at Codex `2ef0f66`, Gemini CLI
`eecccfc`, OpenCode `d9dacaf`, Pi `fb248c7`, Qwen Code `2ad81c6e`, Kilo
`3c674d7`; Claude Code's and Copilot CLI's docs, 2026-11-22).

**Files:**
- Create: `crates/sekisho-catalog/src/instructions.rs` (the
  `instructions` source kind), `crates/sekisho-store/migrations/0014_instructions.sql`
  (adds `instructions` to the source kind check of 0009, and
  `instruction` to the entry kind checks of 0009, 0010 and 0011),
  `crates/sekisho-cli/src/install/instructions.rs` (the parts every
  adapter shares: the origin heading, joining for one-value tools, a
  plugin's `instructions/` with `applyTo`, the 16 KiB warning)
- Modify: `crates/sekisho-catalog/src/{names.rs,lib.rs,unicode.rs,environment.rs,sekisho_format.rs,delivery.rs,source.rs}`,
  `crates/sekisho-store/src/catalog/` (the 16 KiB check on environment
  saves and on applies), `crates/sekisho-server/src/` (environments'
  `instructions` in JSON and YAML; the delivery document),
  `crates/sekisho-cli/src/adapters/{mod.rs,claude_code.rs,gemini_cli.rs,qwen_code.rs,translate.rs}`,
  `crates/sekisho-cli/src/install/{plan.rs,files.rs}`
- Test: `crates/sekisho-catalog/tests/content_sources.rs`,
  `crates/sekisho-store/tests/catalog.rs`,
  `crates/sekisho-server/tests/delivery.rs`,
  `crates/sekisho-cli/tests/instructions.rs`
- Docs: `docs/catalogs.md` (the `instructions` source kind, its limits
  and refused characters, why, and how to write instructions that help:
  few, specific, written by people, long material as skills);
  `docs/environments-and-keys.md` (an environment's and a toolkit's
  `instructions` list, in order); `docs/cli.md` (where Claude Code,
  Gemini CLI and Qwen Code get them, and that Sekisho never writes a
  repository's own `AGENTS.md` or `CLAUDE.md`); `docs/api.md` if its
  environment fields table lists kinds.

**Interfaces:**
- `EntryKind::Instruction` (`instruction`), `SourceKind::Instructions`
  (`instructions`);
- an `instructions` source holds `*.md` files at its folder's top level,
  each one instruction named by its file stem (the entry name rule).
  Each is checked by `instructions::check(name, bytes) -> Result<(), Refusal>`:
  UTF-8, not empty, no frontmatter (a first line of `---` refuses), at
  most `MAX_INSTRUCTION_BYTES = 4096`, and `unicode::invisible(text)`
  finds no zero-width (U+200B–U+200D, U+2060, U+FEFF), bidirectional
  (U+061C, U+200E, U+200F, U+202A–U+202E, U+2066–U+2069) or tag
  (U+E0000–U+E007F) character (D221). Other files in the folder are
  ignored, as in a `prompts` source;
- environments and toolkits gain `instructions: [EntryRef]`, kept in
  order (`environment_catalog.position`, as every kind today). An
  environment delivers its own first, then each toolkit's in the order
  the toolkits are listed, each once.
  `MAX_ENVIRONMENT_INSTRUCTION_BYTES = 16384` over what it delivers:
  - a save over it is a 422 naming the total;
  - an apply that would take an environment over it refuses that entry's
    or toolkit's new version, which keeps its last, as any refused entry
    (no sync changes a running environment by itself);
- delivered instructions are `DeliveredEntry`s of kind `instruction`, one
  file each, in the environment's order; `ContentKind::Instructions`;
  `Layering.instructions`;
- `install::instructions::heading(env, entry) -> String` gives the first
  line of every file: the text's own first heading if it has one, else
  the name, then `(Sekisho environment <env>, instruction <name>)`; the
  text follows without its own first heading. `joined(scope) -> String`
  gives the scope's instructions for one-value tools, each under its
  heading, in installed-environment order;
- plugins' `instructions/*.instructions.md` (APM) are read by
  `translate.rs`: no `applyTo`, or `applyTo: "**"`, is unconditional;
  any other `applyTo` is path-scoped (D224).

**What it writes** (D222; the other five tools in Tasks 8 and 9):
- Claude Code: `.claude/rules/sekisho-<env>-<name>.md`, or
  `~/.claude/rules/` for `--global`. Rules are loaded at launch with the
  same priority as `.claude/CLAUDE.md` and don't count as a `CLAUDE.md`,
  so the repository's `AGENTS.md` still loads. A plugin's path-scoped
  file gets `paths:` frontmatter. Plugins reach Claude Code as a
  marketplace (D193), so a plugin's `instructions/` stay inside the
  plugin unless Step 1 finds that Claude Code doesn't load them there.
- Gemini CLI: `.gemini/sekisho/<env>/<name>.md`, and one block in
  `GEMINI.md` with an `@./.gemini/sekisho/<env>/<name>.md` line per
  instruction:

  ```markdown
  <!-- sekisho:start: managed by `sekisho use`; edits are overwritten -->
  @./.gemini/sekisho/payments/style.md
  <!-- sekisho:end -->
  ```

  A `GEMINI.md` that doesn't exist is created (and excluded, D206). One
  Sekisho didn't write is asked about before the block is added (D202),
  and only the block is ever changed. Gemini CLI reads only `GEMINI.md`
  unless `context.fileName` says otherwise; when that setting leaves
  `GEMINI.md` out, the instructions are skipped with the warning naming
  the setting, never written into the files it names (D223). With
  `--global`: an extension `~/.gemini/extensions/sekisho-<env>/`
  (`gemini-extension.json` with `name`, `version` from the delivery
  revision, and `contextFileName: "SEKISHO.md"`, which holds the joined
  instructions). Path-scoped plugin instructions are skipped (D205).
- Qwen Code: `.qwen/rules/sekisho-<env>-<name>.md` (loaded in trusted
  folders; `use` says once when the folder isn't trusted), or
  `~/.qwen/rules/` (`$QWEN_HOME/rules`) for `--global`. Path-scoped
  plugin instructions get `paths:` frontmatter.
- Never, for any tool (D223): a root `AGENTS.md`, `CLAUDE.md`,
  `.claude/CLAUDE.md`, `AGENTS.override.md` or
  `.github/copilot-instructions.md`. A plugin's top-level `AGENTS.md` is
  skipped with the warning. The engine (`install::files`) refuses an
  adapter's write to any of those paths, so a later adapter can't slip
  one in.

- [x] **Step 1: Verify against each tool at the commits above** (and at
  Task 12's pins when it runs):
  - Claude Code's rules loading, and whether a plugin's own files reach
    the model;
  - Gemini CLI's `@` import in `GEMINI.md` from `.gemini/` (the memory
    import processor's allowed paths) and extensions' `contextFileName`;
  - Qwen Code's `rulesDiscovery.ts` frontmatter keys (`paths:`);
  - record what was read in the ledger.
- [x] **Step 2: Write the failing tests**

```rust
// crates/sekisho-catalog/tests/content_sources.rs
#[test] fn an_instructions_source_has_one_entry_per_markdown_file() {}
#[test] fn an_instruction_over_4_kib_is_refused() {}
#[test] fn an_instruction_with_frontmatter_is_refused() {}
#[test] fn an_instruction_with_any_invisible_character_is_refused() {
    // U+200B, U+202E, U+E0041 each refuse, naming the code point and line, never quoting the text
}
// crates/sekisho-store/tests/catalog.rs
#[tokio::test] async fn an_environment_over_16_kib_of_instructions_is_refused() {}
#[tokio::test] async fn an_apply_that_would_pass_16_kib_keeps_the_last_version() {}
#[tokio::test] async fn instructions_keep_their_order_and_come_once() {
    // own [b, a], toolkit t1 [a, c], toolkit t2 [d]: delivered b, a, c, d
}
// crates/sekisho-server/tests/delivery.rs
#[tokio::test] async fn instructions_are_delivered_in_order() {}
// crates/sekisho-cli/tests/instructions.rs
#[test] fn claude_code_gets_one_rule_file_each_with_its_origin() {}
#[test] fn gemini_cli_gets_an_import_block_and_never_edits_outside_it() {}
#[test] fn a_gemini_md_the_person_wrote_is_asked_about() {}
#[test] fn gemini_cli_global_gets_an_extension() {}
#[test] fn qwen_code_gets_rule_files() {}
#[test] fn path_scoped_plugin_instructions_reach_only_tools_that_scope() {}
#[test] fn root_instruction_files_are_never_written() {
    // every adapter's output for a delivery with instructions and a plugin AGENTS.md: no AGENTS.md, CLAUDE.md,
    // .claude/CLAUDE.md, AGENTS.override.md or .github/copilot-instructions.md; the engine refuses a forged write to each
}
#[test] fn two_environments_with_one_instruction_name_and_other_text_clash() {}
#[test] fn over_16_kib_of_always_loaded_text_warns() {}
#[test] fn a_dropped_instruction_is_removed() {}
```

- [x] **Step 3: Run them to see them fail** (`cargo test -p sekisho-catalog -p sekisho-store -p sekisho-server -p sekisho-cli`).
- [x] **Step 4: Implement** as the interfaces say. Migration 0014 only
  widens checks (no data changes). The delivered instructions are part
  of the document's revision, so a changed instruction makes `status`
  report the install behind (Task 10).
- [x] **Step 5: Run the tests**, the workspace and clippy, then the e2e
  catalog tests (`make e2e` in WSL, or by hand), since a source kind was
  added.
- [x] **Step 6: Docs** as listed, written from the code as built.

*As built (2026-11-25):* Step 1 read Gemini CLI at `eecccfc` (to
`08e9a20f7`), Qwen Code at `2ad81c6e` (to `27ff5f4c81`) and Claude Code's
docs: Claude Code loads no instruction text from inside a plugin, so a
plugin's `instructions/` are written out as rules
(`.claude/rules/sekisho-<env>-<plugin>-<name>.md`); Qwen Code reads
project rules only at the Git root, so its `note` says when the folder is
below one. `instructions::check(bytes) -> Result<&str, String>`, plus
`title` and `apply_to_and_body` (APM's `applyTo`) in `sekisho-catalog`;
`unicode::invisible`. The store's tests are in `tests/environments_keys.rs`;
the save refusal is a 422 on `instructions`, the apply refusal a
`refused` row naming each environment (`environments::instructions_over`),
the entry's applied revision and removed mark restored. In the CLI,
`install::instructions::{collect, heading, joined, is_own_instructions_file,
is_agents_md}`; `heading(env, plugin, name, text)`; the scope-wide join
for Codex and Pi is left to Task 8 on `joined`. GEMINI.md's block is a
key file of `Format::MarkdownBlock` (each import line a key, `true`), the
person's own GEMINI.md a consent item once; Gemini CLI's global
instructions are an extension per environment
(`~/.gemini/extensions/sekisho-<env>/`, `SEKISHO.md`); `RenderContext.read`
lets it respect `context.fileName`. The engine refuses own instruction
files in projects and at the top of tool and user homes, in any case.
Clashes are by instruction name across environments (the files carry the
environment's name). `Rendered.always_loaded` and
`ToolLock.always_loaded` give `use`'s 16 KiB warning over all of a
scope's environments. Every ruling is in the ledger.

- [x] **Step 7: Commit** (`8861fa4`)

```bash
git add crates/sekisho-catalog crates/sekisho-store crates/sekisho-server crates/sekisho-cli docs/catalogs.md docs/environments-and-keys.md docs/cli.md docs/api.md
git commit -m "feat: instructions every session loads, delivered as each tool's own files"
```

### Task 7c: The coding tool on every model call (D226–D230)

Added 2026-11-22 for the user's D226, after Task 7b. Plan 4 only sends
the header and keeps it from reaching providers; plan 6 reads, records
and reports it (design 9.6, "The coding tool behind each call"). Research:
`.private/research/coding-tool-attribution.md` (ACH `fc69e6c`, Obot
`1bdd468d5`; Codex `2ef0f66`, Gemini CLI `eecccfc`, Qwen Code
`2ad81c6e`, OpenCode `d9dacaf`, Kilo `3c674d7`, Pi `fb248c7`; Claude
Code's gateway guide and Copilot CLI's docs, 2026-11-22).

**Files:**
- Modify: `crates/sekisho-core/src/lib.rs` (`TOOL_HEADER`),
  `crates/sekisho-gateway/src/render.rs` (`TOOL_HEADER` in the
  list removed before the provider, beside `x-sekisho-model`),
  `crates/sekisho-gateway/tests/golden/basic.yaml`,
  `crates/sekisho-cli/src/adapters/{mod.rs,claude_code.rs,gemini_cli.rs,qwen_code.rs}`
  (`Adapter::tool_id()`, the header in each config or `RunSpec`),
  `crates/sekisho-cli/src/run.rs` (the proxy adds the header for a
  `RunSpec` that asks for it)
- Test: `crates/sekisho-gateway/tests/render.rs`,
  `crates/sekisho-cli/tests/{claude_code.rs,gemini_and_qwen.rs,run.rs}`,
  `crates/sekisho-e2e/tests/hosts.rs` (the mock never sees the header)
- Docs: `docs/cli.md` (each tool sends `x-sekisho-tool`; what it is for;
  that it never decides access); `docs/gateway.md` (the header is removed
  before the provider).

**Interfaces:**
- `pub const TOOL_HEADER: &str = "x-sekisho-tool"` in `sekisho_core`
  (both `sekisho-cli` and `sekisho-gateway` depend on it; the CLI has the
  gateway crate only as a test dependency);
- `Adapter::tool_id(&self) -> &'static str`: `claude-code`, `codex`,
  `gemini-cli`, `qwen-code`, `opencode`, `kilo-cli`, `pi`, `copilot-cli`,
  the names `use` and `run` already take;
- `RunSpec.tool_header: bool`: the proxy sets `x-sekisho-tool` on each
  request it forwards, overwriting any copy.

**What it writes** (D227; Codex, Copilot CLI, OpenCode, Kilo CLI and Pi
in Tasks 8 and 9):
- Claude Code: `x-sekisho-tool: claude-code` as a line of
  `ANTHROPIC_CUSTOM_HEADERS` in the settings' `env`, kept as a merged
  line, so the person's own lines stay (D202 when the key is theirs);
- Gemini CLI: `sekisho run` sets `GEMINI_CLI_CUSTOM_HEADERS` (`Name:
  Value` pairs separated by commas, `customHeaderUtils.ts` at `eecccfc`),
  appending to a value the person already has;
- Qwen Code: `x-sekisho-tool` in the Sekisho provider's
  `generationConfig.customHeaders`.

- [x] **Step 1: Verify** each tool's header syntax at its pinned version
  (`ANTHROPIC_CUSTOM_HEADERS` lines, `GEMINI_CLI_CUSTOM_HEADERS` pairs,
  Qwen's `customHeaders`), and that agentgateway v1.7.0 runs the
  `extAuthz` policy before the transformation that removes the header, so
  plan 6's hook can read it (`working-with-agentgateway`; the render test
  and an e2e request show both).
- [x] **Step 2: Write the failing tests**

```rust
// crates/sekisho-gateway/tests/render.rs
#[test] fn the_tool_header_never_reaches_the_provider() {}
// crates/sekisho-cli/tests/claude_code.rs
#[test] fn claude_code_sends_its_tool_header_beside_the_persons_own() {}
// crates/sekisho-cli/tests/gemini_and_qwen.rs
#[test] fn gemini_cli_and_qwen_code_send_their_tool_headers() {}
// crates/sekisho-cli/tests/run.rs
#[tokio::test] async fn the_proxy_sets_the_tool_header_and_overwrites_a_copy() {}
// crates/sekisho-e2e/tests/hosts.rs
#[tokio::test] #[ignore] async fn providers_never_see_the_tool_header() {}
```

- [x] **Step 3: Run them to see them fail.**
- [x] **Step 4: Implement** as the interfaces say. `extAuthz` doesn't
  read the header yet (plan 6, D228), so nothing about access, budgets
  or prices changes.
- [x] **Step 5: Run the tests**, the workspace and clippy, then e2e
  (`make e2e` in WSL, or by hand).
- [x] **Step 6: Docs** as listed, written from the code as built.
**As built (2026-11-25):** `sekisho_core::TOOL_HEADER`; no
`Adapter::tool_id()` (the name is `Tool::as_str()`). Claude Code: a new
merge key kind, `merge::line_key`, one `Name: Value` line of
`env.ANTHROPIC_CUSTOM_HEADERS` found by name, the person's lines kept, and
a warning when the committed `.claude/settings.json` sets the variable
(hidden in the person's sessions). Gemini CLI: `RunSpec.tool_header:
true`, so the run's proxy sets the header, not `GEMINI_CLI_CUSTOM_HEADERS`
(D227 amended). Qwen Code: each provider's
`generationConfig.customHeaders`. `run::start(gateways, tokens,
tool_header)`. Found: agentgateway v1.7.0 sends `extAuthz` only the
`includeRequestHeaders` (default `authorization`), so plan 6 lists the
header there. Rulings in the ledger.

- [x] **Step 7: Commit** (`bfb0392`)

```bash
git add crates/sekisho-core crates/sekisho-gateway crates/sekisho-cli crates/sekisho-e2e docs/cli.md docs/gateway.md
git commit -m "feat(cli): each coding tool names itself to the gateway, which keeps the name from providers"
```

### Task 8: Codex and GitHub Copilot CLI

**Files:**
- Create: `crates/sekisho-cli/src/adapters/codex.rs`,
  `crates/sekisho-cli/src/adapters/copilot_cli.rs`
- Test: `crates/sekisho-cli/tests/codex_and_copilot.rs`
- Docs: `docs/cli.md` (what each gets; for Codex, the profile and
  `codex --profile sekisho-<env>` or `sekisho run codex`; for Copilot CLI,
  that it reads the model provider from environment variables only, so
  it starts through `sekisho run copilot-cli`)

**What it writes:**
- Codex (read at `1826d80`, `codex-rs/model-provider-info/src/lib.rs`,
  `codex-rs/config/src/loader/mod.rs`): D192's profile file (or
  `config.toml` keys for `--global`) with `model` (the `openai` default),
  `model_provider = "sekisho-<env>"` and `[model_providers.sekisho-<env>]`
  `name`, `base_url = "<gateway_url>/openai/v1"`, `wire_api =
  "responses"`, `[model_providers.sekisho-<env>.auth] command =
  "<sekisho>"`, `args = ["token"]`, `refresh_interval_ms = 300000`;
  project `.codex/config.toml` `[mcp_servers.<name>]` (`command`,
  `args`, `env`); skills in `.agents/skills/`; prompts skipped (Codex has
  no project prompts; Step 1 confirms) or written as skills if Step 1
  finds a better home; plugins as a Codex marketplace
  (`.agents/plugins/marketplace.json`) if Step 1 confirms Codex reads a
  project one, else translated. Codex loads project config only in a
  trusted folder: `use` says so once when the folder isn't trusted in
  `$CODEX_HOME/config.toml`, and never marks it trusted itself.
- Copilot CLI (read at `020bbc0`'s changelog; the CLI is closed source,
  so its `copilot help providers-env` and `copilot help environment` are
  the reference in Step 1): `RunSpec` env `COPILOT_PROVIDER_TYPE`,
  `COPILOT_PROVIDER_BASE_URL`, `COPILOT_PROVIDER_API_KEY_COMMAND="<sekisho>
  token"`, `COPILOT_MODEL` (D208's format); MCP servers in `.mcp.json`
  (shared with Claude Code, D201) or `~/.copilot/mcp-config.json` for
  `--global`; skills in `.agents/skills/`; prompts in
  `.github/prompts/<name>.prompt.md` if Step 1 confirms it reads them;
  plugins through a local directory marketplace if Step 1 confirms the
  shape it reads.
- Instructions (Task 7b's shared parts; D222, D223):
  - Codex: `developer_instructions` in the project's `.codex/config.toml`
    (not in `PROJECT_LOCAL_CONFIG_DENYLIST`, read at `2ef0f66`; a
    trusted project only) or `$CODEX_HOME/config.toml` for `--global`,
    set to `joined(scope)`. A value the person set is asked about
    (D202). The project value replaces the global one in Codex, which
    `use` and `status` say (D214). Never `AGENTS.override.md`, which
    would replace the repository's `AGENTS.md`;
  - Copilot CLI: `.github/instructions/sekisho-<env>-<name>.instructions.md`
    with `applyTo: "**"` frontmatter, or
    `$COPILOT_HOME/instructions/` (`~/.copilot/instructions/`) for
    `--global`; a plugin's path-scoped file keeps its `applyTo`.
- The tool header (Task 7c; D227): Codex gets `x-sekisho-tool = "codex"`
  in the Sekisho provider's `http_headers`; Copilot CLI sends no custom
  headers, so its `RunSpec` sets `tool_header`.

- [x] **Step 1: Verify** each fact above against the pinned versions
  (Codex's source; Copilot CLI's built-in help in the installed package),
  including whether Copilot CLI needs a GitHub sign-in with a custom
  provider (its changelog says it works signed out), and each tool's
  `layering` (D214): for Codex, that a project install's profile and a
  global install's `config.toml` keys never meet (the profile applies
  only with `--profile` or `sekisho run codex`) while `mcp_servers` and
  skills from `$CODEX_HOME` and the project both load. Record each.
- [x] **Step 2: Write the failing tests** (Codex's profile and the
  untouched user `config.toml` comments; the project file holds no
  provider; Copilot's `RunSpec`; both through `no_tool_file_holds_a_token`;
  `codex_gets_its_instructions_in_developer_instructions`,
  `a_developer_instructions_the_person_set_is_asked_about`,
  `copilot_cli_gets_instruction_files_for_every_path`, and both in
  `root_instruction_files_are_never_written`).
- [x] **Step 3: Run them to see them fail.**
- [x] **Step 4: Implement.**
- [x] **Step 5: Run the tests** and clippy.
- [x] **Step 6: Docs** as listed.
**As built (2026-11-27):** read Codex `rust-v0.172.0` and Copilot CLI
1.0.117's changelog and command reference (ledger). Codex: the profile
file and, for `--global`, the same keys in `config.toml`, plus the profile
there too so `sekisho run codex` (`codex --profile sekisho-<env>`) works in
both scopes; `auth.timeout_ms = 15000`; MCP servers forward the person's
variables in `env_vars`; `developer_instructions` holds a marked section
per environment (`merge::section_key`, asked about beside the person's own
text) instead of one joined value; path-scoped instructions skipped; no
prompts; plugins taken apart; a trust note. Copilot CLI (D232): through
the run's proxy with the run's key, not the key command; `.mcp.json`
shared with Claude Code in its exact form; instructions with `applyTo`;
no prompts; plugins taken apart. Both share `.agents/skills/`
(`~/.agents/skills/` globally). `translate::Layout` generalised (skills
root, servers file and key, commands, `UserVars`); `Adapter::start_hint`.

- [x] **Step 7: Commit** (`8db394c`)

```bash
git add crates/sekisho-cli docs/cli.md
git commit -m "feat(cli): Codex and GitHub Copilot CLI adapters"
```

### Task 9: OpenCode, Kilo CLI and Pi

**Files:**
- Create: `crates/sekisho-cli/src/adapters/opencode.rs`,
  `crates/sekisho-cli/src/adapters/kilo_cli.rs`,
  `crates/sekisho-cli/src/adapters/pi.rs`
- Test: `crates/sekisho-cli/tests/opencode_kilo_pi.rs`
- Docs: `docs/cli.md` (what each gets; all three start through
  `sekisho run`)

**What it writes:**
- OpenCode (read at `88c90d0`, `packages/core/src/config/variable.ts`,
  `packages/schema/src/provider.ts`): `opencode.json` in the project with
  one provider per format with a default (D208): `sekisho-anthropic`
  (`@ai-sdk/anthropic`), `sekisho-openai` (`@ai-sdk/openai-compatible`,
  Chat Completions), `sekisho-gemini` (`@ai-sdk/google`), each
  `options.baseURL` `{env:SEKISHO_RUN_URL}/env/<env>/<format path>` and
  `options.apiKey` `{env:SEKISHO_RUN_KEY}`, `models` listing the models
  its API reaches, `model` the first listed model, `small_model` the small
  model; `mcp.<name>` as `{type: "local", command: [command, …args],
  enabled: true, environment}` with `{env:VAR}` references; skills in
  `.opencode/skills/`, prompts in `.opencode/commands/<name>.md`; plugins
  translated (commands, agents with lowercase tool names, skills, MCP
  servers), hooks skipped.
- Kilo CLI (read at `fc6a474`): OpenCode's shapes in `kilo.json`, but
  `{env:}` resolves only in the user's global config, so the providers go
  to the global `kilo.json` named `sekisho-<env>-<format>` (D192) and the
  project file names its `model` by that ID.
- Pi (read at `653f332`, `packages/coding-agent/docs/models-configuration.md`,
  `src/core/resolve-config-value.ts`): a `!command` key is cached for the
  whole process, so Pi starts through `sekisho run`; providers in
  `models.json` (`baseUrl`, `api` of `anthropic-messages`,
  `openai-completions` or `google-generative-ai`, `apiKey:
  "$SEKISHO_RUN_KEY"`, `authHeader: true`, `models`); MCP servers in
  `.pi/mcp.json`; skills in `.pi/skills/`, prompts in `.pi/prompts/`
  (global: `$PI_CODING_AGENT_DIR` or `~/.pi/agent/`, ACH's finding).
- Instructions (Task 7b's shared parts; D222, D223):
  - OpenCode: `.opencode/sekisho/<env>/<name>.md`, and their absolute
    glob `<folder>/.opencode/sekisho/*/*.md` as an array item of
    `instructions` in `opencode.json` (a relative entry is searched only
    up to the Git root: ACH's finding, read again at `d9dacaf`); entries
    from every config file are unioned, so the person's own stay. With
    `--global`, the same under the global config folder;
  - Kilo CLI: the same in `kilo.json` (read at `3c674d7`: a project's
    `instructions` may read only files inside the project root, which
    these are);
  - Pi: `.pi/APPEND_SYSTEM.md` (trusted projects) or
    `~/.pi/agent/APPEND_SYSTEM.md` for `--global`, holding
    `joined(scope)`. A file the person wrote is asked about (D202). The
    project file replaces the global one ("not combined"), which `use`
    and `status` say (D214).
- The tool header (Task 7c; D227): `x-sekisho-tool` in the Sekisho
  providers' `headers` for OpenCode and Kilo CLI, and in `models.json`'s
  `headers` for Pi.

- [x] **Step 1: Verify** against each source at its pinned version:
  OpenCode's provider package names it installs at runtime (and that
  restricted networks then need the npm registry, D199's mirror), its
  `mcp` local schema, skills and commands folders; Kilo's config file
  name, where `{env:}` resolves, and its folders; where Pi reads
  `models.json` (agent folder only, or the project too), whether
  `$SEKISHO_RUN_URL` can reach its `baseUrl`, and its prompts folder;
  and each tool's `layering` of global and project config (D214;
  OpenCode merges its global and project config files, so check which
  wins a key both set). Record each.
- [x] **Step 2: Write the failing tests** for each adapter's files and
  `RunSpec`, the OpenCode MCP shape, Kilo's global provider, and
  `no_tool_file_holds_a_token`; for instructions,
  `opencode_and_kilo_name_instruction_files_by_absolute_path`,
  `the_persons_own_instructions_entries_stay`,
  `pi_gets_its_instructions_in_append_system`,
  `an_append_system_the_person_wrote_is_asked_about`, and all three in
  `root_instruction_files_are_never_written`.
- [x] **Step 3: Run them to see them fail.**
- [x] **Step 4: Implement.**
- [x] **Step 5: Run the tests** and clippy.
- [x] **Step 6: Docs** as listed.
**As built (2026-11-27):** read OpenCode V2 `8815bc9` and V1 `v1.19.6`,
Kilo `698ff4e`, Pi `ccda1f7` (ledger). OpenCode in `.opencode/opencode.json`
(V1 format, which V2 reads), Kilo in `.kilo/kilo.json` with its providers
in the global `kilo.json`; providers `sekisho-<env>-<format>`; MCP servers
without `{env:}` (both inherit the environment); `instructions` an
absolute entry per file (V2 allows a glob only in the file name); the
three AI SDK packages ship with OpenCode. Pi: the user's D233, a fixed
extension `.pi/extensions/sekisho-<env>.ts` registering providers inside
`sekisho run pi` only, which passes `--provider`/`--model`;
`APPEND_SYSTEM.md` a section per environment (`Format::MarkdownSections`).
All three share `.agents/skills/`; plugin agents skipped;
`translate::Commands` (TOML, Markdown, none).

- [x] **Step 7: Commit** (`6684df9`)

```bash
git add crates/sekisho-cli docs/cli.md
git commit -m "feat(cli): OpenCode, Kilo CLI and Pi adapters"
```

### Task 10: `sekisho status`

**Files:**
- Create: `crates/sekisho-cli/src/commands/status.rs`
- Modify: each adapter's `unmanaged` (D211), `crates/sekisho-server/src/main.rs`
- Test: `crates/sekisho-cli/tests/status.rs`
- Docs: `docs/cli.md` (`status` and `--offline`, `--json`; the unmanaged
  report never leaves the machine)

**What it shows**, for the folder's install (or `--global`):
- each environment installed (D215), each tool's model environment
  (D216), and per environment its tools and whether it is current (the delivery
  document's `revision` against the lock's), with the server's changes
  as `+ ~ -` by entry;
- the person's spend (`GET /api/v1/me/spend`);
- quarantined entries still installed, with "run `sekisho use` to remove
  them";
- drift: each file or key whose hash differs from the lock (hand
  edits), and each missing one;
- unmanaged config: per tool, MCP servers and plugin marketplaces in its
  project and user config that Sekisho didn't write (the other scope's
  install, recorded in its lock, is Sekisho's);
- the other scope (D214): in a folder, the global install too when it
  holds environments for the same tool that the folder doesn't, with
  what each adds to a session
  here and which install wins each name both define, and for Codex and
  Pi that the folder's instructions replace the global install's
  (D222); under `--global`, nothing about projects (Sekisho keeps no
  list of them).

`--offline` skips the server (drift and unmanaged only).

- [x] **Step 1: Write the failing tests** (`status_says_when_the_environment_changed`,
  `hand_edits_and_missing_files_are_drift`,
  `quarantined_entries_still_installed_are_named`,
  `unmanaged_mcp_servers_and_marketplaces_are_listed`,
  `the_global_install_is_shown_in_a_folder`,
  `every_environment_in_the_folder_is_shown` (D215, D216),
  `offline_asks_the_server_nothing`).
- [x] **Step 2: Run them to see them fail.**
- [x] **Step 3: Implement.**
- [x] **Step 4: Run the tests** and clippy.
- [x] **Step 5: Docs** as listed.
**As built (2026-11-27):** `commands::status_report` (a serde
`StatusReport`, what `--json` prints) and `status`; `install::status`
(`drift`, `installed_adapters`, `layered_here`); every adapter's
`unmanaged` through `adapters::unmanaged_in` and `ConfigList`s (MCP servers
for all eight, Claude Code's marketplaces); `layered_notices` shared with
`use`; states `current`, `changed`, `unchecked`, `unreachable`,
`unavailable`. The Makefile's `--help` check gains `status`, so the commit
adds the `Makefile`.

- [x] **Step 6: Commit** (`ce758b2`)

```bash
git add crates/sekisho-cli crates/sekisho-server/src/main.rs docs/cli.md
git commit -m "feat(cli): sekisho status with drift, spend, quarantine and unmanaged config"
```

### Task 11: `sekisho check`

**Files:**
- Create: `crates/sekisho-cli/src/commands/check.rs`
- Modify: `crates/sekisho-server/src/main.rs`
- Test: `crates/sekisho-cli/tests/check.rs` (plan 3's fixture folders)
- Docs: `docs/cli.md` (`check`, with a GitHub Actions example that runs
  it on pull requests); `docs/catalogs.md` and
  `docs/environments-and-keys.md` (Git mode): check before merging

**Interfaces:** `sekisho check <path> [--kind catalog|skills|plugins|prompts|instructions|environments]
[--folder <sub>] [--server] [--json]`; default kind `catalog`. Offline,
it runs `sekisho_catalog::check::check_source` (or the environment YAML
checks, `environment::parse_yaml` and the field rules that need no
store), prints each refusal and warning with its path, and exits 3 when
anything is refused. `--server` then sends every reference (toolkits'
members, environments' entries) to `POST /api/v1/check/references` with
the current credential. Container image digests and agent cards, which
need the network, are left to the sync and said so once.

- [x] **Step 1: Write the failing tests** (`a_clean_source_passes`,
  `refusals_exit_3_with_paths`, `environment_files_are_checked_offline`,
  `server_checks_references`).
- [x] **Step 2: Run them to see them fail.**
- [x] **Step 3: Implement.**
- [x] **Step 4: Run the tests** and clippy.
- [x] **Step 5: Docs** as listed.
**As built (2026-11-28):** `commands::check` over
`sekisho_catalog::check::check_source` for every source kind (Git mode's
environments included), `CheckOutput { text, failed }`, exit 3 from
main.rs after the report; `--server` batches toolkit members not in the
folder and environments' references to `POST /api/v1/check/references`;
`--folder`, `--json`. The Makefile's `--help` check gains `check`, so the
commit adds the `Makefile`.

- [x] **Step 6: Commit** (`3cd4a19`)

```bash
git add crates/sekisho-cli crates/sekisho-server/src/main.rs docs/cli.md docs/catalogs.md docs/environments-and-keys.md
git commit -m "feat(cli): sekisho check for catalog sources and Git-mode environments"
```

### Task 12: Acceptance end to end, with the real tools

**Files:**
- Create: `e2e/tools.Dockerfile` (Node 22 on Debian trixie, the eight
  tools by `npm install -g` at the pins chosen in Step 1, `uv` and
  `pipx` at pinned versions, `git`, and the `sekisho` binary copied from
  the e2e image), `crates/sekisho-e2e/tests/delivery.rs`
- Modify: `e2e/docker-compose.yml` (a `tools` service, idle, on the
  stack's network), `crates/sekisho-testkit` (the mock model serves an
  npm registry and a Python simple index with publish times, and records
  each request's query and whether its body held a test's marker),
  `Makefile` (`images` builds the tools image),
  `crates/sekisho-e2e/src/lib.rs` (helpers that run a command in the
  tools container), `crates/sekisho-auth` and
  `crates/sekisho-server/src/config.rs` (an `e2e`-build-only
  `SEKISHO_E2E_ACCESS_TOKEN_SECONDS`, refused by a plain build like
  `SEKISHO_E2E_BARE_ROUTE`)
- Docs: `docs/README.md` (what is proven end to end now: each tool
  through the gateway; the "not yet proven" list); `README.md` (status
  paragraph); `docs/cli.md` (the tool versions proven);
  `docs/testing-on-linux.md` and `docs/testing-on-linux-by-hand.md` (the
  tools image)

**Tests**, each tool run non-interactively in the `tools` container after
`sekisho use` against the stack (most with `SEKISHO_KEY`; one with a
session signed in through the device flow and kept in memory by
`sekisho run`, since Docker's default seccomp profile blocks keyutils):
- `claude_code_calls_its_default_model` (`claude -p`), and with a small
  model, that the background calls use it;
- `codex_calls_through_the_responses_route` (`codex exec --profile
  sekisho-<env>`), proving plan 1's untested Responses route with a real
  client;
- `gemini_cli_calls_through_the_gemini_route` (`sekisho run gemini-cli --
  -p …`), recording whether it sends `alt=sse` (D210);
- `opencode_kilo_pi_qwen_and_copilot_call_their_defaults`, each through
  `sekisho run`;
- for each: the mock received the environment's default model on the
  expected route, no request carried a Sekisho token upstream, and the
  spend was charged to the key's owner or the signed-in person;
- `a_session_outlives_its_access_token` (`sekisho run` with
  `SEKISHO_E2E_ACCESS_TOKEN_SECONDS=20`, two requests 30 s apart);
- `a_budget_refusal_reaches_each_tool` (risk 5): each tool's output on a
  429 `budget_exhausted`, recorded; a tool that hides Sekisho's message
  gets D209's follow-up;
- `local_servers_hold_to_the_applied_time` (D200): the command `use`
  wrote for an `npx` and a `uvx` server, run in the container against the
  mock registries, installs the dependency version published before the
  entry's applied time, not the newer one;
- `an_apm_plugin_reaches_claude_code` (a plugin packed with `apm pack`,
  from plan 3's fixtures): its command and agent load (`claude -p
  "/<plugin>:<command>"` reaches the mock with the command's text);
- `a_quarantine_reaches_the_machine`: quarantine a skill, `status` names
  it, the next `use` removes it;
- `status_reports_unmanaged_mcp_servers`;
- `instructions_reach_every_tool` (D220, D222): an environment with an
  instruction holding a run-unique marker; after `use`, each of the
  eight tools' first model request reaches the mock with the marker in
  its system or developer text (the mock records whether a request
  carried the marker, never the body), the repository's own `AGENTS.md`
  in the fixture folder still reaches Claude Code, Codex and OpenCode
  (its own marker too), and no root instruction file changed;
- `two_environments_in_one_folder` (D215, D216): `use a`, then `use b`
  with another skill and a local MCP server, into Claude Code: `claude
  -p` reaches a's default model, b's skill and server load (`claude mcp
  list`), and the spend is charged to a; `use b --models` moves the
  next call to b's default; a `use` of an environment delivering a's
  skill with other content exits 3 and writes nothing.

- From Task 8 (2026-11-27), checks with the real tools: Copilot CLI
  loads an `applyTo: "**"` instruction at session start, not only once a
  file is touched; it expands `${NAME:-}` in `.mcp.json` (written in
  Claude Code's form); its base URLs `…/anthropic` and `…/openai/v1` with
  `COPILOT_PROVIDER_API_KEY`; Codex's `--profile` with `auth.command` on
  Windows (`sekisho` resolved on `PATH`).
- [x] **Step 1: Choose the tools' versions**: for each package, the
  newest release at least 14 days old (`npm view <pkg> time --json`);
  write them into `e2e/tools.Dockerfile` and this plan.
- [x] **Step 2: Write the tests** (they fail: no tools image).
- [x] **Step 3: Build the stack** (`make images`, then `docker compose -f
  e2e/docker-compose.yml up -d --wait`; the e2e image built offline with
  vendored crates as `CLAUDE.local.md` says, the tools image from npm).
  Docker Desktop's memory is limited: run nothing else.
- [x] **Step 4: Run** `cargo test -p sekisho-e2e -- --ignored
  --test-threads=1` twice; every earlier e2e test still passes.
  Fix what fails, test first; a tool fact that differs from an adapter
  is fixed in that adapter with an *As built* note.
- [x] **Step 5: Docs** as listed, and the design's risks 5 and 8 updated
  with what was proved (a private note, not committed).
- [x] **Step 6: Commit** (`6b17d74`, 2026-11-29)

```bash
git add e2e/tools.Dockerfile e2e/docker-compose.yml crates/sekisho-testkit crates/sekisho-e2e crates/sekisho-auth crates/sekisho-server/src/config.rs Makefile docs/README.md README.md docs/cli.md docs/testing-on-linux.md docs/testing-on-linux-by-hand.md
git commit -m "test(e2e): every release 1 coding tool through the gateway, set up by sekisho use"
```

*As built (2026-11-28):* pins Claude Code 2.1.325, Codex 0.169.0, Gemini
CLI 0.68.0, OpenCode 1.19.5, Copilot CLI 1.0.112, Pi 1.5.2, Qwen Code
0.27.3, Kilo CLI 7.8.28, uv 0.13.8, pipx 1.18.16, npm `--before` the same
day. The tools container reaches the stack on loopback ports through
socat (the CLI sends tokens over plain HTTP only to loopback), so
`SEKISHO_GATEWAY_URL` is `http://127.0.0.1:3000`; the short-token test
runs on a second replica, `sekisho-short`, since the helpers keep an
admin session for 50 minutes; package registries take `http://` where
`SEKISHO_E2E_PLAIN_HTTP` allows it. Found with the real tools and fixed:
Gemini CLI and Pi load a project's settings only in a trusted folder (Pi's
`use` note added; the tests trust as a person would); Codex reads
`.codex/config.toml` only with `--trust`; Claude Code `-p` makes no
background call (the small model is proved with `--model haiku`); the
budget 429 made tools retry for minutes, so the user decided 402 with
`x-should-retry: false` (D234); Claude Code 2.1.325 doesn't register a
folder marketplace from project settings, so the user decided `use` and
`uninstall` run `claude plugin marketplace add` and
`claude plugin install` (D235). Codex's `--profile` on Windows was not run (no Codex on
this machine); the rest of Task 8's checks passed.

Then the independent review (Global Constraints) of the whole range.

*Review (2026-11-29, fresh-context Opus, `df4c0d0..6b17d74`):* one
Critical and three Important, fixed test first. C1, a lock this machine
didn't write is never acted on, each lock signed per machine (D236), so
`uninstall` can't be made to write into the person's home by a repository's
`.sekisho/lock.json`; worktrees get their exclude block in the shared
`info/exclude`. I1, rewrites keep a file's mode. I2, `claude plugin` runs in
the project folder. I3, home-folder files several scopes deliver are counted
across the machine's installs, and Claude Code's marketplace is
`sekisho-<env>-<8 hex>` per project (D237). Eight minors deferred.

*After the plan (2026-11-30):* the CLI never saw the variables that move a
tool's home. `Vars::from_process` kept only `SEKISHO_*`, `PATH` and
`PATHEXT`, and every test gave `ToolHomes` its variables directly. Found
by running the binary with `CODEX_HOME` set in the evals spike. The same
filter missed Windows' `Path`, so `use` never found `claude` when the
variable had that spelling. `ToolHomes::variable` is now the one list of
those variables, and `Vars` asks for each by name. The lock's new `homes`
records each tool's home. When a tool's home moved, `use` changes nothing
and says to run `uninstall` first (D244, decided). `uninstall`, `status`
and `held_elsewhere` use the recorded home, `claude plugin` commands run
by `uninstall` included; `run` refuses; a relative folder is ignored
(D245). Tests: `sekisho-cli`'s `tests/moved_homes.rs`, and
`sekisho-server`'s `tests/cli_environment.rs`, the first to run the
binary with its own environment. Known gap: Claude Code's plugin
registrations for a project install aren't in the lock, so they stay
behind when `CLAUDE_CONFIG_DIR` changes (documented).
