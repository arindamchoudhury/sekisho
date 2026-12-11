### Task 1: The catalog library's rules

**Files:**
- Create: `crates/sekisho-catalog/Cargo.toml`, `crates/sekisho-catalog/src/lib.rs`, `src/names.rs`, `src/labels.rs`, `src/pins.rs`, `src/unicode.rs`, `src/source.rs`
- Modify: `Cargo.toml` (workspace member dependency `sekisho-catalog`, `semver`, `glob`)
- Test: unit tests in each module; `crates/sekisho-catalog/tests/rules.rs`

Docs: none (a library nothing calls yet).

**Interfaces:**
- Produces (`sekisho_catalog`):
  - `names::{SourceName, EntryName, EntryRef, EntryKind, SourceKind}`:
    `SourceName::parse(&str) -> Result<SourceName, NameError>` (slug, not
    `environments` unless `SourceName::git_mode()`); `EntryName::parse`;
    `EntryRef { name: EntryName, source: Option<SourceName> }` with
    `parse("name@source")` and `Display`; `EntryKind::{McpServer,
    A2aAgent, Skill, Plugin, Prompt}` with `as_str()` (`mcp_server`…),
    `path_segment()` (`mcp-servers`…) and `from_path_segment`;
    `SourceKind::{Catalog, Skills, Plugins, Prompts, Environments}` with
    `as_str`/`parse` and `entry_kinds() -> &'static [EntryKind]`.
  - `labels::Labels(BTreeMap<String, String>)`: `Labels::new(map) ->
    Result<Labels, Vec<(String, String)>>` (field `labels.<key>`, message);
    `Labels::from_yaml(&serde_yaml_ng::Value)` for scalar coercion.
  - `pins::{NpmPackage, PythonPackage, ImageRef, PinError}`:
    `NpmPackage::parse_exact(&str)`, `PythonPackage::parse_exact(&str)`,
    `ImageRef::parse(&str)` with `registry()`, `repository()`, `tag()`,
    `digest()`, `with_digest(String) -> ImageRef`, `Display` in canonical
    form.
  - `unicode::{scan, Scan, Finding}`: `scan(&str) -> Scan { critical:
    Vec<Finding>, warnings: Vec<Finding> }`, `Finding { line: usize,
    column: usize, codepoint: char, what: &'static str }`.
  - `source::{SourceUrl, GitRef, Folder}`: `SourceUrl::parse(&str,
    allow_plain_http: bool)` with `host()`, `port()`, `as_str()`;
    `GitRef::parse`; `Folder::parse` (empty = root) and `join(&Path)`.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-catalog/tests/rules.rs
#[test] fn entry_names_follow_the_agent_skills_rule() {
    // ok: "pdf", "code-review", 64 chars; refused: "", 65 chars, "Pdf", "-a", "a-", "a--b", "a_b", "a.b"
}
#[test] fn references_name_an_entry_and_maybe_a_source() {
    // "pdf" -> source None; "pdf@team-skills" -> Some; "pdf@" , "@x", "a@b@c" refused; Display round-trips
}
#[test] fn environments_is_reserved_for_git_mode() {}
#[test] fn labels_follow_the_rules() {
    // "cost-centre" -> "4711" ok; 33 labels refused; "Cost" refused; "sekisho-env" refused; value "" and " x" and "a\u{7}" refused;
    // 256-char value ok, 257 refused; each error names labels.<key>
}
#[test] fn yaml_scalars_become_label_text() { /* cost-centre: 4711 -> "4711"; true -> "true"; {a: b} refused */ }
#[test] fn npm_packages_need_one_exact_version() {
    // ok: "@modelcontextprotocol/server-github@2025.4.8", "pkg@1.2.3-beta.1"; refused: "pkg", "pkg@latest",
    // "pkg@^1.2.3", "pkg@1.x", "pkg@>=1", "git+https://x", "file:../x", "https://x/y.tgz", "pkg@1.2"
}
#[test] fn python_packages_need_one_exact_version() {
    // ok: "mcp-server-fetch==0.6.2", "mcp-server-fetch@0.6.2", "pkg==1.0.0rc1"; refused: "pkg", "pkg>=1", "pkg~=1.0",
    // "pkg===1", "pkg==1.*", "pkg==1,<2", "git+https://x", "pkg @ https://x"
}
#[test] fn image_references_normalise_like_docker() {
    // "nginx:1.27" -> registry-1.docker.io / library/nginx / tag 1.27; "ghcr.io/a/b@sha256:<64 hex>" keeps digest;
    // "localhost:5000/x:1" keeps the registry; "x" has tag None; "x:Bad Tag" refused; digest of 63 hex refused
}
#[test] fn critical_characters_are_found_with_their_place() {
    // "ok\nab\u{202E}c": critical at line 2, column 3, U+202E; "\u{E0041}" critical; "\u{200B}" warning only;
    // a leading U+FEFF is neither; one elsewhere is a warning
}
#[test] fn source_settings_cannot_be_options_or_escape() {
    // URLs: "-x", "ssh://h/r", "file:///r", "git://h/r", "ext::sh", "https://u:p@h/r", "https://h/r?x", "http://h/r" refused
    //   (http allowed only with allow_plain_http); refs: "--upload-pack=x", "-b", "a..b", "a//b", "a@{1}", "/a" refused, "main", "v1.2.0", "release/2026" ok;
    // folders: "../x", "a/../b", "/abs", "a\\b" refused; "", "catalog", "a/b" ok
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog`
Expected: compile errors (the crate is empty).

- [ ] **Step 3: Implement the modules**

`sekisho-catalog` depends on `sekisho-core` (for slug rules: move core's
private `is_slug` to `pub(crate)` use through a `SourceName` built with
`name_type!` in `sekisho_core::names`, re-exported here), `serde`,
`serde_json`, `serde_yaml_ng`, `semver`, `thiserror`. `ImageRef` follows
Docker's reference grammar (`distribution/reference`): the first segment
is a registry when it has `.` or `:` or is `localhost`. `scan` walks
`char_indices` counting lines and columns from 1.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-catalog && cargo clippy -p sekisho-catalog --all-targets -- -D warnings`
Expected: PASS, no warnings.

- [ ] **Step 5: Pin and commit**

Run `pin-versions.sh --lock --since HEAD`, apply any pins, then:

```bash
git add Cargo.toml Cargo.lock crates/sekisho-catalog crates/sekisho-core/src/names.rs
git commit -m "feat(catalog): names, references, labels, exact versions and hidden characters"
```

