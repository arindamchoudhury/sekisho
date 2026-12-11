### Task 2: MCP servers and A2A agents from a `catalog` source

**Files:**
- Create: `crates/sekisho-catalog/src/tree.rs`, `src/model.rs`, `src/obot.rs`, `src/sekisho_format.rs`, `src/card.rs`, `src/check.rs`
- Test: `crates/sekisho-catalog/tests/catalog_source.rs`, fixtures under `crates/sekisho-catalog/tests/fixtures/catalog/`

Docs: none (the library only).

**Interfaces:**
- Consumes: Task 1's names, pins and `unicode::scan`.
- Produces (`sekisho_catalog`):
  - `tree::{read_entry_files, TreeFile, Limits, TreeError}`:
    `read_entry_files(root: &Path, dir: &Path, limits: &Limits) ->
    Result<Vec<TreeFile>, TreeError>`, `TreeFile { path: String /* posix,
    relative to dir */, bytes: Vec<u8>, executable: bool }`, sorted by
    path; `.git` skipped; symlinks, escapes and limits are errors with a
    reason. `Limits::DEFAULT` holds Global Constraints' values.
  - `model::EntrySpec` (serde, `#[serde(tag = "kind", rename_all =
    "snake_case")]`): `McpServer(McpServerSpec)`, `A2aAgent(A2aAgentSpec)`,
    `Skill(SkillSpec)`, `Plugin(PluginSpec)`, `Prompt(PromptSpec)`.
    `McpServerSpec { description, runtime: McpRuntime, config:
    Vec<ConfigField>, tool_preview: Vec<ToolPreview>, unsupported_tools:
    Vec<String>, static_oauth: bool }`; `McpRuntime::{Remote { url },
    Npx { package: NpmPackage, args }, Uvx { package: PythonPackage,
    command: Option<String>, args }, Container { image: ImageRef, command:
    Option<String>, args, port: Option<u16>, path: Option<String> }}`;
    `ConfigField { key, name, description, required, sensitive, value:
    Option<String>, target: ConfigTarget /* Env | Header */ }`;
    `A2aAgentSpec { description, url, card_url: Option<String>, card:
    Option<PinnedCard> }`; `PinnedCard { json: serde_json::Value,
    versions: Vec<String>, bindings: Vec<String> }`.
  - `model::{CheckedEntry, Refusal, Warning, SourceCheck, ObotVmcp,
    VmcpComponent}`: `CheckedEntry { kind: EntryKind, name: EntryName,
    path: String, spec: EntrySpec, files: Vec<TreeFile> }` with
    `digest(&self) -> String` (Global Constraints' revision digest, hex);
    `Refusal { path, kind: Option<EntryKind>, name: Option<String>, reason
    }`; `Warning { path, message }`; `SourceCheck { entries, refused,
    warnings, vmcps: Vec<ObotVmcp> }` (Task 4 adds `environments`). `ObotVmcp { key: EntryName,
    display_name, description, components: Vec<VmcpComponent>,
    differences: Vec<String> }`, `VmcpComponent { server: EntryName,
    tools: Option<Vec<String>> }`.
  - `card::{check_card, CARD_LIMIT}`: `check_card(bytes: &[u8]) ->
    Result<PinnedCard, String>` (D163: object, `name`, v1.0
    `supportedInterfaces[]` with `protocolBinding`/`protocolVersion`, or
    v0.3 `url` with `protocolVersion`/`preferredTransport`; critical
    hidden characters refused). Plan 5 reuses it.
  - `check::check_source(kind: SourceKind, root: &Path) ->
    Result<SourceCheck, CheckError>` and `check_source_with(kind, root,
    &CheckOptions { allow_plain_http: bool })`, the first being the
    second with `false`; for `Catalog` they run this task's
    readers, and `CheckError` is only for a source that can't be read at
    all (missing folder, over 1,000 catalog files).

The two catalog formats:

- **Obot** (any item without `apiVersion`): `type` absent or `entry`,
  else `vmcp`; name from `entryKey`, else `name`, made into an
  `EntryName` (lowercase, every run of other characters to one `-`,
  trimmed, cut to 64 then re-trimmed); `shortDescription`, else
  `description`; `runtime` and its config block as in Obot's
  `MCPServerCatalogEntryManifest`; `remoteConfig.fixedURL` is the URL;
  `config[]` kept (a `value` with `sensitive: true` refuses the entry,
  D168); `toolPreview`, `metadata.unsupportedTools` (comma-separated) and
  `remoteConfig.staticOAuthRequired` kept. Refused with a reason:
  `openapi`, `composite`, a `remoteConfig.urlTemplate` or `hostname`
  without `fixedURL`, `tunnelName`, an inexact package, a bad image.
  Ignored and listed as a warning: `egressDomains`, `denyAllEgress`,
  `resources`, `startupTimeoutSeconds`, `minObotVersion`,
  `maxObotVersion`, `injectObotHeaders`, `healthzPath`. A `vmcp` item
  becomes an `ObotVmcp`: components' `mcpServerCatalogEntryKey` made into
  names of this source; `toolOverrides[].enabled` names become the
  allow-list; a renamed tool (`overrideName`), `toolPrefix`, `profiles`,
  `configuration`, `forceSingleUser`, `toolSearch` and a key with `::`
  become `differences`.
- **Sekisho** (`apiVersion: sekisho/v1alpha1`, unknown fields refused):
  `kind: MCPServer` with `name`, `description`, exactly one of `remote:
  {url}`, `npx: {package, args}`, `uvx: {package, command, args}`,
  `container: {image, command, args, port, path}`, and `config` as
  above; `kind: A2AAgent` with `name`, `description`, `url`, optional
  `card_url`.

A remote or agent URL is `https://` (plain `http` only with
`CheckOptions::allow_plain_http`), with no user info or fragment. Every
catalog file is scanned for hidden characters (critical refuses each item
in the file). Two items with one name are both refused.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-catalog/tests/catalog_source.rs (fixture folders per case)
#[test] fn obot_items_become_entries() {
    // a list file with npx (pkg@1.2.3), uvx (pkg==0.6.2), containerized (ghcr.io/o/i:1.0, port 8080, path /mcp) and remote (fixedURL)
    // -> four McpServer entries named from entryKey / name ("GitHub Issues" -> "github-issues")
}
#[test] fn obotcatalogs_patterns_choose_the_files() {
    // .obotcatalogs "servers/*.yaml"; .ignoreobotcatalogs "servers/old.yaml"; hidden folder skipped; README.md never read
}
#[test] fn more_than_1000_catalog_files_fail_the_source() {}
#[test] fn inexact_and_unsupported_items_are_refused_with_reasons() {
    // npx "pkg" -> reason names "exact version"; openapi, composite, urlTemplate, tunnelName -> refused, reasons name each;
    // the other items of the same file still become entries
}
#[test] fn hosting_fields_are_ignored_and_listed() { /* egressDomains, resources -> one Warning each, entry kept */ }
#[test] fn sensitive_values_in_a_catalog_are_refused() {}
#[test] fn duplicate_names_are_both_refused() {}
#[test] fn vmcp_items_become_offers_with_differences() {
    // components a, b; b has toolOverrides enabled [x, y] and one overrideName -> tools Some([x, y]) and a difference naming the rename;
    // profiles -> difference; "other::c" -> difference, component skipped
}
#[test] fn sekisho_format_has_agents_and_servers() {
    // kind A2AAgent with url and card_url; kind MCPServer remote; an unknown field refused; two runtimes refused
}
#[test] fn urls_must_be_https() { /* http remote refused unless allow_plain_http; user info refused */ }
#[test] fn critical_characters_refuse_the_items_of_a_file() {}
#[test] fn symlinks_and_escaping_paths_are_refused() {
    // tree.rs on a folder with a symlink to the parent, and a file named via "..": TreeError names the path, nothing outside is read
}
#[test] fn cards_are_checked() {
    // v1.0 card with supportedInterfaces [{protocolBinding: JSONRPC, protocolVersion: "1.0"}] -> versions ["1.0"], bindings ["JSONRPC"];
    // v0.3 card with url -> ok; no name -> refused; an array -> refused; 1 MiB + 1 -> refused; U+202E in description -> refused
}
#[test] fn the_digest_follows_spec_and_files() { /* same input same digest; one byte changed -> differs; file order irrelevant */ }
```

Symlink fixtures are created by the test at run time (a helper that
skips on Windows when symlinks need privileges, and says so).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog --test catalog_source`
Expected: compile errors for `check_source` and the model types.

- [ ] **Step 3: Implement `tree`, `model`, `obot`, `sekisho_format`, `card` and `check`**

The walker follows Obot's `WalkCatalogFiles` (Obot's basename patterns
match at any depth, path patterns from the root; `glob::Pattern` with
`require_literal_separator`). Items decode through `serde_yaml_ng::Value`
first, so one bad item doesn't lose its file's others.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-catalog && cargo clippy -p sekisho-catalog --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sekisho-catalog
git commit -m "feat(catalog): read Obot and Sekisho catalogs of MCP servers and A2A agents"
```

