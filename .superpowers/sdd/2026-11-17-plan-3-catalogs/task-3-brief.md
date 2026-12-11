### Task 3: Skills, plugins and prompts

**Files:**
- Create: `crates/sekisho-catalog/src/skills.rs`, `src/plugins.rs`, `src/apm.rs`, `src/prompts.rs`, `src/launch.rs`
- Modify: `crates/sekisho-catalog/src/check.rs`, `src/model.rs`
- Test: `crates/sekisho-catalog/tests/content_sources.rs`, fixtures under `tests/fixtures/{skills,plugins,prompts}/`

Docs: none (the library only).

**Interfaces:**
- Consumes: Task 2's `tree`, `model`, `CheckedEntry`; Task 1's pins.
- Produces:
  - `model::SkillSpec { description, license: Option<String>,
    compatibility: Option<String> }`; `PluginSpec { description, version:
    Option<String>, mcp_servers: Vec<PluginMcpServer>, apm_checked: bool
    }`; `PluginMcpServer { name: String, launch: Launch }`;
    `launch::Launch::{Npx(NpmPackage), Uvx(PythonPackage), Docker { image:
    ImageRef }, Remote { url }, Other { command: String }}`;
    `PromptSpec { description }`. Files live in `CheckedEntry::files`.
  - `launch::parse_stdio(command: &str, args: &[String]) ->
    Result<Launch, String>`: `npx` (skip `-y`, `--yes`, `-q`; `-p X`,
    `--package X`, `--package=X` name the package; else the first
    non-flag argument), `uvx` (`--from X`, else the first non-flag;
    `--with` refused, since it adds unpinned packages), `docker run`
    (skip `-i`, `-t`, `-it`, `--rm`, `-d`; flags with a value: `-e`,
    `--env`, `--env-file`, `-v`, `--volume`, `--mount`, `--name`,
    `--network`, `-p`, `--publish`, `-w`, `--workdir`, `--entrypoint`,
    `-u`, `--user`, `--platform`, `-l`, `--label`; the first other
    argument is the image; anything else after `docker` refused).
    Packages and images must pass Task 1's rules.
  - `apm::verify_bundle(dir: &Path, files: &[TreeFile]) ->
    Result<bool /* checked */, Vec<String>>` per D169: `Ok(false)` with no
    `apm.lock.yaml` or no `pack.bundle_files`; errors for a mismatch, a
    missing file, an unlisted file other than `apm.lock.yaml` and
    `plugin.json`, a symlink, a key that escapes, an unknown `algo:`
    prefix.

Discovery per kind:
- **skills:** every folder under the source folder with a regular-file
  `SKILL.md`; a skill's folder isn't searched for more skills; frontmatter
  by Obot's rules (`name` equal to the folder name and an `EntryName`,
  `description` 1–1,024 characters, `compatibility` at most 500); a
  `SKILL.md` without frontmatter is refused.
- **plugins:** `.claude-plugin/marketplace.json` in the source folder
  lists them (`plugins[].name`, `plugins[].source`, `metadata.pluginRoot`
  as the base of relative sources); a string source is a relative path
  inside the source folder; an object source (`github`, `url`,
  `git-subdir`, `npm`, …) is refused: "add <repo> as a source of its
  own" (D170). Without a marketplace, the folder itself if it has a
  manifest, else each child folder with one. A manifest is
  `.claude-plugin/plugin.json`, else `plugin.json`; its `name` must be an
  `EntryName` and equal the marketplace's name when both exist. MCP
  servers come from `.mcp.json` (`mcpServers`) and from the manifest's
  `mcpServers` (an object, or a path to a JSON file inside the plugin):
  `command` servers go through `parse_stdio`, `url` servers must be
  `https`; a server whose `npx`, `uvx` or `docker` launch isn't exact
  refuses the plugin. Then `apm::verify_bundle`.
- **prompts:** every `*.md` under the source folder except `README.md`
  (any case) and hidden folders; the name is the file stem, an
  `EntryName`; optional frontmatter `description`; the entry's one file
  is the Markdown file, stored as `<name>.md`.

Every text file of a skill, plugin or prompt is scanned (Task 1); a
critical finding refuses the entry, a warning is listed with its path,
line and column.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-catalog/tests/content_sources.rs
#[test] fn skills_are_folders_with_skill_md() {
    // pdf/SKILL.md (name pdf) with scripts/x.py (executable kept) -> one entry, two files; nested pdf/inner/SKILL.md not an entry
}
#[test] fn skill_frontmatter_follows_obots_rules() { /* name mismatch, missing description, 1025-char description, no frontmatter -> refused */ }
#[test] fn a_marketplace_lists_its_plugins() { /* two relative sources, metadata.pluginRoot "./plugins" honoured */ }
#[test] fn marketplace_sources_cannot_leave_the_repository() {
    // "../outside", "/abs" -> refused; {"source":"github","repo":"o/r"} -> refused naming "o/r" and "add it as a source"
}
#[test] fn apm_bundles_are_plugins() {
    // root plugin.json + agents/, skills/, commands/, instructions/, hooks/ + apm.lock.yaml with matching bundle_files -> apm_checked true
}
#[test] fn apm_bundle_hashes_are_checked() {
    // one changed byte -> refused naming the file; a listed file missing; an unlisted extra file; "sha256:" prefix accepted;
    // "sha512:" refused; plugin.json and apm.lock.yaml unlisted but allowed
}
#[test] fn bundle_file_keys_cannot_leave_the_plugin() { /* "../x" key -> refused */ }
#[test] fn plugin_mcp_servers_need_exact_versions() {
    // .mcp.json: npx -y pkg@1.2.3 ok; npx pkg refused; uvx --from pkg==1 tool ok; uvx --with x pkg==1 refused;
    // docker run -i --rm -e K ghcr.io/o/i:1.0 ok (tag kept for the sync to resolve); node ./server.js -> Other, ok
}
#[test] fn prompts_are_markdown_files() { /* release-notes.md -> prompt "release-notes"; README.md skipped; "Bad Name.md" refused */ }
#[test] fn hidden_characters_refuse_or_warn() { /* U+202E in a skill's script -> refused; U+200B in a prompt -> entry plus a warning with line and column */ }
#[test] fn limits_refuse_an_entry() { /* a file over 10 MiB (sparse temp file) -> refused; 5,001 files -> refused */ }
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog --test content_sources`
Expected: compile errors.

- [ ] **Step 3: Implement the readers and wire them into `check_source`**

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-catalog && cargo clippy -p sekisho-catalog --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sekisho-catalog
git commit -m "feat(catalog): skills, plugins (with APM bundle checks) and prompts"
```

