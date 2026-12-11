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

- [ ] **Step 1: Verify against each tool at the commits above** (and at
  Task 12's pins when it runs):
  - Claude Code's rules loading, and whether a plugin's own files reach
    the model;
  - Gemini CLI's `@` import in `GEMINI.md` from `.gemini/` (the memory
    import processor's allowed paths) and extensions' `contextFileName`;
  - Qwen Code's `rulesDiscovery.ts` frontmatter keys (`paths:`);
  - record what was read in the ledger.
- [ ] **Step 2: Write the failing tests**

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

- [ ] **Step 3: Run them to see them fail** (`cargo test -p sekisho-catalog -p sekisho-store -p sekisho-server -p sekisho-cli`).
- [ ] **Step 4: Implement** as the interfaces say. Migration 0014 only
  widens checks (no data changes). The delivered instructions are part
  of the document's revision, so a changed instruction makes `status`
  report the install behind (Task 10).
- [ ] **Step 5: Run the tests**, the workspace and clippy, then the e2e
  catalog tests (`make e2e` in WSL, or by hand), since a source kind was
  added.
- [ ] **Step 6: Docs** as listed, written from the code as built.
- [ ] **Step 7: Commit**

```bash
git add crates/sekisho-catalog crates/sekisho-store crates/sekisho-server crates/sekisho-cli docs/catalogs.md docs/environments-and-keys.md docs/cli.md docs/api.md
git commit -m "feat: instructions every session loads, delivered as each tool's own files"
```

