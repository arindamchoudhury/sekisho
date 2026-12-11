# Team instructions: how environments should deliver always-loaded guidance

Research note, 2026-11-22, second pass. Prompted by a r/SATNA_PROJECT post
on "harness engineering" (`1xyrkvz`, 2026-11-17), which lists AGENTS.md
among the things around a model that make an agent reliable. The first
pass (same day) compared ACH, Obot, APM and the eight tools' files. This
pass adds the standards, every delivery channel (files, MCP, hooks, the
gateway), the tools' own organization features, other prior art, and the
research on what makes instruction files help or harm. Not a decision;
section 9 lists what the user is asked.

**Read:**

- Rule-7 projects: ACH `fc69e6c` (2026-11-22), Obot `1bdd468d5`
  (2026-11-20), APM `6f1e56aae` (v0.37.0), agentgateway `v1.7.0`.
- Shallow clones in that session's scratchpad (`tools/`, `ref/`):
  - the tools: Codex `2ef0f66`, Gemini CLI `eecccfc`, OpenCode `d9dacaf`,
    Pi `fb248c7`, Qwen Code `2ad81c6e`, Kilo `3c674d7`;
  - the standards: `agentsmd/agents.md` `d001185`,
    `modelcontextprotocol/modelcontextprotocol` `862397c`,
    `agentskills/agentskills` `83021e2`;
  - other prior art: `intellectronica/ruler` `cb99402`,
    `dyoshikawa/rulesync` `2773930`.
- Docs: Claude Code's "How Claude remembers your project", and Copilot
  CLI's custom-instructions and hooks references (docs.github.com), all
  read 2026-11-22.
- Third-party sources are marked as such.

## 1. The problem

A team wants every coding session to know a few things the code doesn't
show: run `make check` not `cargo test`; never touch `migrations/` by hand;
our API errors follow RFC 9457. Today each repository's owner writes an
`AGENTS.md`, and each tool reads a different file. An environment already
decides a team's models, MCP servers, skills, plugins and budgets. It is
the natural owner of these few lines.

What Sekisho has today:

- the `prompts` kind is slash commands (`.claude/commands/<name>.md`,
  Gemini TOML commands), triggered by the person, never always loaded;
- design 9.10 (decided 2026-11-15, with D146) promises that a plugin's
  `instructions/` folder (as APM bundles carry it) reaches each tool, but
  **plan 4 has no step for it** (0 matches for "instruction");
- nothing lets an environment say "every session loads this".

## 2. What the standards say

- **AGENTS.md** (agents.md, now stewarded under a technical charter) is
  a convention for a repository's own file. Its one precedence rule is
  "The closest AGENTS.md to the edited file wins; explicit user chat
  prompts override everything." It defines no includes, no rules folder
  and no organization layer.
- **MCP server instructions** (`instructions` on `initialize` and
  `server/discover`, draft schema): "Natural-language guidance describing
  the server and its features … should focus on information that helps
  the model use the server effectively". The MCP blog (2025-11-03) adds
  that hosts decide whether to use them at all. So they are for "how to
  use these tools", not for a team's coding standards.
- **SEP-2640, Skills over MCP** (Final, extensions track, 2026-04-23)
  serves Agent Skills as `skill://` resources. Hosts "MUST tag MCP-served
  skill content with its originating server identity", treat it as
  untrusted ("The model, not the host, decides whether to follow a
  skill's instructions"), and gate any code it asks to run. Host support
  is prototype forks of Gemini CLI and Codex and an unreleased Claude Code
  prototype. It is the right shape for on-demand skills later, and the
  wrong one for standards meant to carry the team's authority.
- **Agent Skills** load on demand from their description (progressive
  disclosure), so a skill is never always loaded.

## 3. Every channel, and how it fares

### 3.1 A file of Sekisho's own that each tool loads (first pass, confirmed)

| Tool | Project | Global | Caveat |
|---|---|---|---|
| Claude Code | `.claude/rules/*.md` without `paths:`, "loaded at launch with the same priority as `.claude/CLAUDE.md`" | `~/.claude/rules/` | Rules files **do not** stop Claude reading a repo's `AGENTS.md`. A `CLAUDE.md` would ("Your `CLAUDE.md` files only") |
| Codex | `developer_instructions` in `.codex/config.toml` (not in `PROJECT_LOCAL_CONFIG_DENYLIST`; sent as a `developer` message; trusted projects only) | `~/.codex/config.toml` | One string per layer: a project value replaces the global one. Codex reads one doc file per folder (`AGENTS.override.md` else `AGENTS.md`), so no side file exists. `AGENTS.override.md` would *replace* the repo's `AGENTS.md`: never use it |
| Gemini CLI | none: no rules folder, and extensions are user-level only. An `@./…` import in `GEMINI.md` is the only documented route | an extension `~/.gemini/extensions/sekisho-<env>/` with `contextFileName` | `context.fileName` with a path would work by accident and replace the person's own setting |
| Qwen Code | `.qwen/rules/*.md` without `paths:` (trusted folders) | `~/.qwen/rules/` | Diverged from Gemini CLI. HTML comments stripped |
| OpenCode | a file named in `instructions` of `opencode.json` (absolute path: relative ones search only to the git root, as ACH found); entries from all config files are unioned | global config | |
| Kilo CLI | the same in `kilo.json`; a project's entries may read only files inside the project root | global `kilo.json` | |
| Copilot CLI | `.github/instructions/*.instructions.md` with `applyTo: "**"` | `~/.copilot/instructions/` (`$COPILOT_HOME`) | Combines every file, "no general precedence order" |
| Pi | `.pi/APPEND_SYSTEM.md` (trusted projects) | `~/.pi/agent/APPEND_SYSTEM.md` | One file per scope, and a project file replaces the global one. ACH uses a TypeScript extension instead |

Upsides: visible to the person, read by the tool as its own config, works
offline, no change to any model request. Downsides: each change reaches
a machine only at the next `use` (plan 4's `status` already reports an
install behind its environment, and drift such as a deleted file). And a
person can delete the file, which is honest: guidance isn't a control.

### 3.2 MCP server instructions

agentgateway v1.7.0 builds a multiplexed endpoint's `instructions` from
a preamble (`serverOverrides.instructions`) plus each upstream's, labelled
`[server]` (`mcp/handler.rs`). Who reads them:

| Tool | How it uses them |
|---|---|
| Gemini CLI | Joined into project memory, trusted folders only (`memoryContextManager.ts`) |
| Qwen Code | Joined into project memory, as Gemini CLI |
| Codex | As the **description of that server's tool namespace** (`rmcp_client.rs`, `namespace_description`) |
| OpenCode, Kilo | An `<mcp_instructions>` block per server |
| Claude Code | Reads them (the MCP blog's own demo) |
| Pi | No use found |

Verdict: right for "how to use Sekisho's tools" text, and Sekisho could
set the preamble. But it is off-spec for standards, it is framed per
server (Codex ties it to tools), it is missing in Pi, and it waits for
plan 5's endpoint.

### 3.3 Session-start hooks

A hook could run `sekisho …` at session start and print the environment's
current instructions, so they would always be fresh.

| Tool | Context from a session-start hook |
|---|---|
| Claude Code | `SessionStart` `additionalContext` |
| Codex | Yes, but each value is capped at **1,000 tokens** (`MAX_ADDITIONAL_CONTEXT_VALUE_TOKENS`); larger output is truncated and spilled to a file |
| Gemini CLI | `SessionStart` "Inject Context" |
| Qwen Code | Yes (#4115) |
| Copilot CLI | `sessionStart` `additionalContext` (10 MiB combined); repository hooks "require workspace admission" |
| OpenCode, Kilo | Only through a JS plugin (`experimental.chat.system.transform`) |
| Pi | Only through an extension (`before_agent_start`) |

Verdict: fresh, but it runs code at every session start, needs the
server or a cache, needs JS/TS code for three tools, and Codex's cap is
too small. More machinery than the files, for freshness that `status`
mostly covers.

### 3.4 The gateway: Sekisho adds the text to each model request (new)

Every model call already passes through Sekisho's route. agentgateway
v1.7.0 has `prompts.prepend`/`append`, and its helpers put system
messages where each API wants them: Anthropic's `system` blocks, Gemini's
`systemInstruction`, Chat Completions and Responses messages
(`llm/src/types/*.rs`). But in the single `llm:` block Sekisho renders
(plan 1d), neither `LocalLLMModels` nor `LocalLLMPolicy` take `prompts`.
Per-environment text would need Sekisho's own `ext_proc` to rewrite
request bodies. It runs with `requestBodyMode: none` today, so every
model request (often hundreds of KB) would then be buffered.

What it would give, which nothing else does:

- all eight tools and any other client, every format, both scopes, with
  no adapter, file, consent prompt or clash rule;
- instructions that are always current and that a person can't delete:
  the honest counterpart of Cursor's enforced Team Rules (section 4);
- keys used without `sekisho use` (CI, and plan 5b's agents) get them
  too.

What it costs:

- the tool doesn't know the text is there, so its context accounting,
  and so its compaction, is off by that much;
- it lands in every call, including the tools' side calls (titles,
  summaries, small-model classifiers that expect a fixed output format),
  where it can do harm;
- the person can't see it in the tool (`/memory`, `/instructions`)
  unless Sekisho shows it;
- tokens on every call, charged to the person (cached reads mostly,
  since the text is a constant prefix per environment);
- body buffering on the hot path.

Verdict: the strongest channel for *required* text, but with real risks.
It deserves its own decision and a spike (Claude Code's and Codex's side
calls, caching), not release 1 by default.

## 4. The tools' own organization features

- **Cursor Team Rules** (third-party summaries of Cursor's docs: dexio.wiki,
  learncursor.dev 2026-10-28, nirmata.com 2026-11-03): rules written in
  the admin dashboard, with no file. Each is marked **required** ("Enforce
  this rule": members can't turn it off) or optional (on by default, a
  member may turn it off), optionally scoped by glob. Precedence is team,
  then project, then user. Cursor itself says AI guidance shouldn't be
  anyone's only security control. **This is the closest analogue to
  Sekisho**, and the shape to learn from.
- **GitHub Copilot organization instructions** work on github.com only:
  "not supported in local client sessions". Copilot CLI ignores them;
  github/copilot-cli#1406 asks for them (open about 284 days).
- **Claude Code managed instructions**: a managed `CLAUDE.md` at a
  system path, or `claudeMd` in `managed-settings.json`. Policy only:
  it needs MDM, so it belongs to Sekisho's release 4 device agent, not
  the CLI.
- **Codex** and **Gemini CLI** have system/managed config layers too,
  which need administrator installs as well.

No vendor offers team instructions across tools on a developer's machine.
That's the gap Sekisho would fill.

## 5. Other prior art

- **ACH** (`fc69e6c`): an `Instruction` kind since v1.2.0 (2026-11-21,
  `7df2427`) with separate rules files per tool; Codex gets none; Markdown
  without frontmatter, 23,900 bytes at most (no reason recorded). In the
  same release it stopped putting a plugin's `AGENTS.md` into the user's
  `CLAUDE.md`, as a security fix.
- **Obot** (`1bdd468d5`): none (its `Instructions` fields are human MDM
  steps).
- **APM** (`6f1e56aae`): native per-file rules where a tool has them;
  otherwise compiles the root `AGENTS.md`/`GEMINI.md`, only where the
  file carries its marker or between `<!-- apm:start -->` and
  `<!-- apm:end -->`.
- **ruler** and **rulesync**: a repository owner keeps one source (e.g.
  `.ruler/`) and generates the root `AGENTS.md` and each tool's files.
  rulesync splits "root" and "non-root" rules. Both are for a repository
  writing its own committed files.

Sekisho is the other case: it writes into a person's checkout of a
repository it doesn't own, which is why ACH backed away from root files.

## 6. What the evidence says about the content

- Gloaguen et al., "Evaluating AGENTS.md" (arXiv:2602.11988, Feb 2026):
  context files don't generally raise task success and raise inference
  cost by over 20%. LLM-generated files were slightly worse than none;
  human-written ones gave a small gain (about 4%, per alphaXiv's
  summary). Agents did follow specific tool recommendations, and the
  authors find files useful "for specifying non-standard coding
  practices".
- "Do Context Files Help Coding Agents?" (arXiv:2607.27250): no
  measurable correctness gain in 3 repositories from always-on or
  on-demand files, but behaviour changes, e.g. running targeted tests
  instead of the slow full suite when told to.
- Lulla et al. (arXiv:2601.20404, per a later paper's summary): lower
  runtime and output tokens. So the cost evidence conflicts.
- McMillan, factorial study (arXiv:2605.10039, May 2026): **no detectable
  effect on adherence from file size, position, file architecture or
  contradictions in adjacent files**. Compliance falls about 5.6% per
  generated function within a session. So several files are no worse
  than one.
- Mehtiyev et al., "When Instruction Files Go Stale" (arXiv:2611.09802,
  Nov 2026): agents follow stale instructions "sometimes even when
  correct information is available elsewhere", and none repaired the
  file. Correcting the instruction ended the wasted work.
- Security: Pillar Security's "Rules File Backdoor" (March 2025, MITRE
  ATLAS AML.CS0041). Zero-width and bidirectional characters hidden in
  `.cursor/rules` or `copilot-instructions.md` steer the agent, and they
  stay invisible in pull-request review. GitHub added a hidden-Unicode
  warning on 2025-05-01. Rules files have no legitimate need for them.

What follows for Sekisho: instructions should be **few, short,
human-written and specific** (commands, paths, non-standard practices),
kept **current from one source**, and **free of hidden characters**.
Long reference material belongs in skills, which load on demand.

## 7. Recommended design (ours)

1. **An `instructions` catalog kind**, its own, not a flag on prompts. A
   prompt is run by the person and an instruction is always loaded; ACH
   reached the same split. Each entry is plain UTF-8 Markdown, synced,
   pinned, applied, owned and quarantinable like any entry. Environments
   and toolkits list them in order. The size cap is 4 KiB each and
   16 KiB per environment: our call, from the evidence above and Codex's
   32 KiB total budget, which the repository's own `AGENTS.md` also
   spends. D168's hidden-character check refuses any zero-width,
   bidirectional or tag character, at sync and again at `use`.
2. **Delivered as files of Sekisho's own (3.1)**, one per entry, each
   starting with a heading naming its origin. For example:
   `# Payments team standards (Sekisho environment payments, instruction style)`.
   This tells both the model and the person where the text comes from,
   which SEP-2640 requires of MCP-served content and Copilot's
   `/instructions` shows. Codex and Pi get all of a scope's
   instructions joined in one value (`developer_instructions`,
   `APPEND_SYSTEM.md`). Gemini CLI projects get an import block in
   `GEMINI.md`, which Sekisho creates when there is none and asks about
   when the person has one. The same consent applies to a person's own
   `APPEND_SYSTEM.md` and `developer_instructions`.
3. **Never write** a root `AGENTS.md`, `CLAUDE.md` or
   `AGENTS.override.md`, and never deliver a plugin's top-level
   `AGENTS.md`. They are files the repository owns. A `CLAUDE.md` would
   silently turn off the repository's `AGENTS.md` in Claude Code, and
   ACH removed the plugin case as a security fix.
4. **Clashes and layering reuse plan 4:**
   - D215/D216: two environments delivering one instruction name with
     different content refuse the install.
   - D214: `use` and `status` say where a project install's instructions
     replace a global install's: Codex and Pi, one value per scope.
   - `status` already reports an install that is behind its environment,
     and drift. Instructions inherit both.
5. **Plugins' `instructions/`** (design 9.10's promise) map onto the same
   targets. APM's `applyTo` becomes `paths:` for Claude Code and Qwen
   Code and stays `applyTo` for Copilot. Unconditional ones reach every
   tool; path-scoped ones reach only those three, and are skipped with
   the warning elsewhere.
6. **Not used:** MCP server instructions for standards (3.2), and hooks
   (3.3). Sekisho may later set its MCP preamble to describe its own
   endpoint (plan 5).
7. **Later, its own decision: required instructions at the gateway
   (3.4).** An environment owner marks an instruction required, as
   Cursor does, and Sekisho adds it to the environment's model requests
   through `ext_proc`. That also reaches CI keys and plan 5b's agents.
   First, a spike on side calls, caching and buffering cost.
8. **Docs** (`docs/catalogs.md`) tell authors what the evidence says:
   few lines, specific, written by people, long material as skills.

Where it goes: a plan 4 task before the remaining adapters (Task 7,
Gemini CLI and Qwen Code, is in progress uncommitted). It needs the kind
in `sekisho-catalog` with its source kind, a store migration, environment
and toolkit lists, the delivery document, the clash check, an output in
each of the eight adapters, and docs. Plus the plugin `instructions/`
step that plan 4 lacks either way.

## 8. Where Sekisho differs, and why

- From **ACH**:
  - Codex is covered (`developer_instructions`);
  - Gemini CLI projects get an import block, and Qwen Code its own rules
    folder;
  - each file carries its origin;
  - a size budget comes from evidence, not an unexplained number;
  - clashes between environments refuse, as for every other kind (ACH
    lets the last install win);
  - `status` reports drift and staleness.
- From **APM, ruler and rulesync**: Sekisho never generates a
  repository's root file. They are tools for the repository's owner;
  Sekisho acts for a person in someone else's repository.
- From **Cursor**: Sekisho can't enforce text in eight tools it doesn't
  ship. Required instructions wait for the gateway channel, rather than
  being called required while living in a file anyone can delete.

## 9. For the user

1. Release 1 gets an `instructions` kind delivered as files (section 7,
   recommended), or not in release 1?
2. Required instructions added at the gateway (3.4): a later release
   after a spike (recommended), release 1, or never?
3. Our calls, open to change: its own kind; 4 KiB each and 16 KiB per
   environment; the origin heading; an import block for Gemini CLI
   projects.
