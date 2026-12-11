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

- [ ] **Step 1: Write the failing tests**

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

- [ ] **Step 2: Run them to see them fail** (`cargo test -p sekisho-cli --test install`).
- [ ] **Step 3: Implement**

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

- [ ] **Step 4: Run the tests** and clippy, then on Linux:
  `make unix` (the symlink tests).
- [ ] **Step 5: Pin and commit**

```bash
git add Cargo.toml Cargo.lock crates/sekisho-cli
git commit -m "feat(cli): the install engine: checked files, merged keys, the lock and the diff"
```

