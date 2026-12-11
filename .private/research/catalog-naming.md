# Naming catalog entries: is a hierarchy possible?

Researched 2026-11-21, while weighing install-wide unique names before plan 4
Task 4 (the install engine). The question: how far can a naming hierarchy
(namespace, then name) go, from the catalog all the way to the names each
coding tool shows, so that two environments in one folder never clash
(D215, D216)?

## 1. Where Sekisho is today

- Identity is two levels: **source → entry**. `EntryName` is the Agent
  Skills rule (1–64 `[a-z0-9-]`), unique within its source and kind
  (`sekisho_core::names`, D167). `SourceName` is unique across the
  install.
- References are `name` or `name@source` (`sekisho_catalog::names::EntryRef`).
  A bare name must be unique among its kind (D167); a toolkit's bare
  reference prefers its own source (D187).
- Delivery (plan 4): skills to `.claude/skills/<name>/`, prompts to
  `.claude/commands/<name>.md`, local MCP servers under
  `mcpServers.<name>`; plugins in a per-environment marketplace
  `sekisho-<env>`, renamed `<source>-<name>` only when two share a name
  (D204); remote MCP and A2A through one endpoint per environment,
  `sekisho-<env>` (D216). A delivered name two environments hold with
  different content refuses the install (D215, the user's; D216).

So the hierarchy already exists in the catalog. The open question is
only the **delivered** name: what the tool sees on disk.

## 2. What ACH, Obot and APM do (rule 7)

| | Catalog identity | Delivered name | On a clash |
|---|---|---|---|
| ACH `2855a07` | Kubernetes object `name` in the operator namespace, or `name@marketplace` for marketplace skills and plugins (`api/ach/v1alpha1/environment_types.go`, `ContextBlock`) | the plain name | `--conflict namespace|skip|overwrite|refuse`, default `namespace`: renames to `<plugin>-<name>` (`internal/cli/namespace/namespace.go`); a second environment's skill becomes `<env>-<name>` (`state/foreign.go`) |
| Obot `1bdd468d5` | a hashed object name per repository and path (`skillObjectName`, `pkg/controller/handlers/skillrepository/scan.go`); the display name repeats freely across sources | the `SKILL.md` `name` (`pkg/localagents/skillarchive.go`) | none: `skills install` extracts into `<dir>/<name>`, the last install wins (`pkg/localagents/directinstall.go`) |
| APM `e74759bca` | `owner/repo[/path]#ref` | the skill's folder name ("If they differ, the folder name wins", `producer/write-primitives.md`) | two plugins shipping one skill name collide in `.claude/`; open as microsoft/apm#1120, the advice is "Install one of them" (`consumer/install-plugins.md`); local files win |

None of the three has a hierarchy that reaches the tool. ACH's renaming
makes a name depend on what else is installed, which D215 refused.

## 3. What each coding tool can show

| Tool | Skills | Prompts / commands | Plugins |
|---|---|---|---|
| Claude Code | flat in `.claude/skills/<name>/`; same name: "Enterprise over personal, and personal over project"; a nested monorepo skill keeps its plain name unless it clashes, then `/apps/web:deploy` | subfolders give `/<folder>:<name>` (`.claude/commands/frontend/component.md` → `/frontend:component`); a skill beats a command of the same name | **`/<plugin>:<skill>`**, "Both load, because plugin skills are namespaced" |
| Codex `1145028` | flat; duplicates load, plain names "only used when the match is unambiguous" (`skills/src/selection.rs`) | (custom prompts superseded by skills) | **`<plugin>:<skill>`**, "Skills from this plugin are prefixed with `<plugin>:`" (`prompts/src/model_messages/plugins.rs`) |
| Copilot CLI | flat; first found wins, project first, plugins after personal | — | `/<plugin>:<skill>` for slash commands; the model's `skill()` tool used bare names unless two collided (github/copilot-cli#5249, closed) |
| Gemini CLI | flat; tiers built-in < extension < user < workspace, the higher wins | subfolders give **`/<folder>:<name>`** (`commands/git/commit.toml` → `/git:commit`); an extension's command that clashes becomes `/<ext>.<cmd>` | extensions (not plugins) |
| Qwen Code | as Gemini CLI (a fork; not checked separately) | as Gemini CLI | — |
| OpenCode `b310a05` | **flat**: the ID is the last folder (`teams/release/SKILL.md` → `release`); "the source registered later supplies the skill" | subfolders give **`/<folder>/<name>`** (`.opencode/commands/team/review.md` → `/team/review`) | JS plugins (no skills) |
| Kilo CLI | as OpenCode (a fork; not checked separately) | as OpenCode | — |
| Pi | **flat**: the frontmatter `name`; "Name collisions keep the first discovered skill and produce a warning" | (not checked) | packages, namespacing not documented (#5249 claims Pi resolves `plugin:skill`; Pi's skills doc doesn't say) |

Findings:

1. **Prompts can be namespaced everywhere they exist**, by a subfolder:
   `/ns:name` in Claude Code, Gemini CLI and Qwen Code, `/ns/name` in
   OpenCode and Kilo CLI.
2. **Skills can be namespaced only by wrapping them in a plugin**, and
   only in Claude Code, Codex and Copilot CLI. In Gemini CLI, Qwen Code,
   OpenCode, Kilo CLI and Pi a skill's name is flat, and a clash is
   settled silently by precedence (the later, the first, or the higher
   tier wins). So for five of the eight tools, a hierarchy must be
   **flattened into the name itself**, such as `acme-deploy`.
3. **Names that change with what else is installed break things.**
   Copilot CLI's #5249: a bare name that "flips from bare to prefixed"
   when an unrelated plugin arrives "breaks any instruction that used the
   bare form". This is ACH's `<env>-<name>` problem, and why D215 refuses
   instead.
4. MCP servers are free-form config keys everywhere, and a tool's MCP
   tool names are prefixed by that key. Remote ones already carry the
   environment (`sekisho-<env>`).

## 4. How registries do hierarchy

- **Agent Skills spec**: no namespace; `name` is 1–64 `[a-z0-9-]`,
  no `--`, and "Must match the parent directory name"
  (agentskills.io/specification).
- **MCP Registry**: `<namespace>/<name>`, the namespace reverse-DNS and
  owned: GitHub sign-in grants `io.github.<user>/*`, a DNS TXT record or
  an HTTP file grants `com.example.*/*`
  (modelcontextprotocol/registry `docs/.../authentication.mdx`).
- **Claude Code and ACH marketplaces**: `plugin@marketplace`, the form
  Sekisho's `name@source` already follows.
- npm `@scope/name`, Kubernetes `namespace/name` and OCI
  `host/namespace/repo` follow the same pattern: one owned namespace, a
  name unique inside it. Each tool or runtime then shows the qualified
  name. Coding tools are the exception: most show only the last part.

## 5. Options

**A. Keep as is (D167, D215, D216).** Names are unique per source, and a
clash refuses the install on the person's machine. Fix one gap either
way: the same entry at another digest (an environment installed before
the entry changed) is not a rename case; the hint should be `sekisho use
<env>` to bring it up to date, or the engine should update both.

**B. Always namespaced delivery.** Every skill and prompt is delivered
as `<ns>:<name>` where the tool has namespaces (plugins in Claude Code,
Codex and Copilot CLI; prompt subfolders) and `<ns>-<name>` where it
doesn't, `<ns>` being the source. No clash is possible and names never
change. Costs: `/deploy` becomes `/acme:deploy` here and `acme-deploy`
there, so the same skill has different names across tools; `SKILL.md`'s
`name` is rewritten for flat tools (the spec requires it to match the
folder); skills that mention each other by name break; plugin wrapping
changes how Claude Code shows and enables skills.

**C. One namespace per source, flattened once at sync (recommended).**
Each source gets an optional `prefix` (an admin setting, empty by
default; `acme-` for example). An entry's **delivered name** is
`prefix + name`, checked against the Agent Skills rule. Delivered names
are unique across the install within each slot the tools share: skills
and prompts together (one slash namespace in Claude Code), local MCP
servers, plugins. A sync that would bring a second holder of a delivered
name refuses that entry, naming the source that holds it and suggesting
a prefix. Everything else follows:
- the hierarchy is install → source (with its prefix) → entry, and
  `name@source` stays the qualified reference;
- a bare reference is always unambiguous, so D187's special rule is no
  longer needed, and D204's `<source>-<name>` plugin renaming goes;
- every tool shows the same short name, which never changes when another
  environment arrives;
- two environments can only overlap on the same entry, so D216's clash
  refusal shrinks to version skew: install the newest digest for both,
  or refuse with the `use` hint;
- the clash moves from a developer's machine, where they can't fix it,
  to the admin's sync, fixed once;
- costs: overlapping public sources (Obot's catalog and a company one
  both with `github`; a skills repository and its fork) need a prefix
  before both can be applied; a prefixed skill's `SKILL.md` `name` is
  rewritten at delivery; plan 3's sync and its e2e (which reuse names
  across runs as `name@source`) change; nothing is deployed, so
  migrating is cheap.

C can later use B's native namespaces in Claude Code, Codex and Copilot
CLI (plugin `prefix` → `/acme:deploy`) as an opt-in, without changing
identity.

## 5a. Each entry kind, and whether a hierarchy can reach the tool

The six kinds are `sekisho_catalog::names::EntryKind`.

| Kind | Where its name ends up | Hierarchy |
|---|---|---|
| Toolkit | nowhere outside Sekisho: catalog and environment definitions only | **full**, Sekisho's own choice |
| A2A agent | a tool name on the environment's MCP endpoint (D100, D105), which Sekisho names | **yes, flattened** into the tool name; the client prefixes it (`mcp__sekisho-<env>__…`), and model APIs allow only `[A-Za-z0-9_-]`, so `_`/`-` separators and a length budget |
| MCP server, remote | behind `sekisho-<env>` (plan 5); its tools are named by Sekisho's endpoint | as A2A: **yes, flattened**, Sekisho's choice |
| MCP server, local | a key in each tool's MCP config (`.mcp.json`, `[mcp_servers.<name>]`, …) | **prefix only**: Codex accepts `[a-zA-Z0-9_:@/.-]` (`validate_mcp_server_name`) but the key becomes part of model-facing tool names, so `acme-github`, not `acme/github` |
| Plugin | Claude Code `name@marketplace` (marketplace is a real second level); Codex marketplaces; other tools get its parts as loose files (D205) | **two levels for identity** in Claude Code and Codex, but the visible prefix of its skills and commands is the plugin name alone (`/<plugin>:<skill>`), so the plugin name must still be unique; elsewhere as skills and prompts |
| Prompt | a command file per tool | **yes, native**, by subfolder: `/ns:name` in Claude Code, Gemini CLI, Qwen Code; `/ns/name` in OpenCode, Kilo CLI; Codex, Copilot CLI and Pi not confirmed (plan 4 Steps 1) |
| Skill | a folder per tool | **no** in Gemini CLI, Qwen Code, OpenCode, Kilo CLI, Pi (flat names); **only by wrapping in a plugin** in Claude Code, Codex, Copilot CLI (`<plugin>:<skill>`) |

## 6. Not settled here

- Whether prompts share the skills slot in every tool or only in Claude
  Code. Claude Code's skill-beats-command rule makes them one slot there,
  and one rule everywhere is simpler.
- Whether Pi's packages namespace anything (#5249's claim, unchecked).
- Qwen Code and Kilo CLI were inferred from their upstreams, not read.
