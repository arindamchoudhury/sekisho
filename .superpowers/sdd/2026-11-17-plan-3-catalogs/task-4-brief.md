### Task 4: The environment format

**Files:**
- Create: `crates/sekisho-catalog/src/environment.rs`
- Modify: `crates/sekisho-catalog/src/check.rs` (the `Environments` kind)
- Test: `crates/sekisho-catalog/tests/environment_format.rs`

Docs: none here; Task 8 documents the format with the API that takes it.

**Interfaces:**
- Consumes: Task 1's `EntryRef`, `Labels`; `sekisho_core::names::{EnvName,
  ModelName}`.
- Produces (`sekisho_catalog::environment`):
  - `EnvironmentDoc { api_version: String, kind: Option<String>, name:
    EnvName, description: String, notice: String, access_groups:
    Vec<String>, models: Vec<ModelName>, default_models: DefaultModels,
    small_model: Option<ModelName>, labels: Labels, mcp_servers:
    Vec<McpServerUse>, a2a_agents: Vec<EntryRef>, skills: Vec<EntryRef>,
    plugins: Vec<EntryRef>, prompts: Vec<EntryRef>, toolkits:
    Vec<EntryRef> }` (`toolkits` after `prompts` in YAML too);
    `DefaultModels { anthropic, openai, gemini: Option<ModelName> }`;
    `McpServerUse { server: EntryRef, tools: Option<Vec<String>> }`
    (serialised as a bare string when `tools` is `None`).
  - `pub const API_VERSION: &str = "sekisho/v1alpha1"` (the server's
    `api::environments::API_VERSION` re-uses it).
  - `parse_yaml(&str) -> Result<EnvironmentDoc, Vec<Problem>>` and
    `from_json_value(serde_json::Value, require_kind: bool) ->
    Result<EnvironmentDoc, Vec<Problem>>`; `Problem { field: String,
    message: String }`, every problem at once, fields named as the API
    names them (`models[1]`, `labels.cost-centre`, `mcp_servers[0].server`).
  - `EnvironmentDoc::to_yaml(&self) -> String` (fields in the order
    above, empty lists and defaults left out).
  - `EnvironmentDoc::check(&self) -> Vec<Problem>`, offline: duplicate
    models or references within a kind, a default or small model not
    listed, tool names that are empty or repeated, the reserved name
    `models`, access-group syntax (`sekisho_core::access::is_group_reference`).
    What needs the install (entries exist, formats reach, owners) is the
    store's (Task 8).
  - In `check_source(Environments, root)`: every `*.yaml`/`*.yml` under
    the folder whose `kind` is `Environment` becomes `(path, doc)` in
    `SourceCheck::environments`; a file that fails is a `Refusal`; two
    files with one name are both refused; a file with `owner` is refused
    ("owners are set in Sekisho").

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn the_yaml_round_trips() { /* the Global Constraints example; parse -> to_yaml -> parse equal */ }
#[test] fn yaml_needs_api_version_and_kind() {}
#[test] fn json_may_leave_out_kind() {}
#[test] fn mcp_servers_take_a_name_or_a_name_with_tools() { /* "github" and {server: "linear@obot", tools: [a]} */ }
#[test] fn toolkits_are_listed_like_entries() { /* toolkits: [finops, data@platform] round-trip; a repeated toolkit -> problem toolkits[1] */ }
#[test] fn every_problem_is_reported_at_once() { /* bad label, unlisted default, duplicate skill -> three problems with fields */ }
#[test] fn owners_and_budgets_are_not_in_the_format() { /* owner: refused; budgets: unknown field refused */ }
#[test] fn an_environments_source_finds_environment_files() { /* two files, one other-kind YAML ignored, one broken refused, a duplicate name refused */ }
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog --test environment_format`
Expected: compile errors.

- [ ] **Step 3: Implement `environment.rs`**

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-catalog && cargo clippy -p sekisho-catalog --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sekisho-catalog
git commit -m "feat(catalog): the sekisho/v1alpha1 environment format"
```

