### Task 11: Gateway agent

**Files:**
- Create: `crates/sekisho-gateway/src/agent.rs`, `tests/agent.rs`
- Modify: `crates/sekisho-server/src/main.rs` (wire the `gateway-agent` subcommand)

**Interfaces:**
- Consumes: Task 7 `/internal/gateway/config`.
- Produces:
  - `AgentConfig { server_url: Url, gateway_token: String, config_path: PathBuf, retry: Duration }`
  - `run_agent(AgentConfig) -> Result<()>`: loops on long-poll with `after=<last version>`
  - `write_atomic(path: &Path, contents: &str) -> io::Result<()>`: writes a temp file in the same directory, fsyncs it, renames it over the target, and sets mode 0600 on Unix
  - The agent keeps the last good file whenever the server is unreachable, answers non-2xx, or sends YAML that doesn't parse
  - CLI: `sekisho gateway-agent --server <url> --config-path <path>`, with the token in `SEKISHO_GATEWAY_TOKEN`

- [ ] **Step 1: Write the failing tests** (a fake server built with axum in the test):

```rust
#[tokio::test] async fn writes_new_versions() { /* fake returns v1 then v2 → file content == v2 within 2 s */ }
#[tokio::test] async fn keeps_last_good_on_server_error_and_bad_yaml() { /* v1 written; fake then returns 500, then 200 with "::not yaml" → file still v1 */ }
#[test] fn write_atomic_replaces_whole_file() { /* existing longer file replaced by shorter content, no leftovers, no temp files remain */ }
```

- [ ] **Step 2: Run** `cargo test -p sekisho-gateway --test agent` — Expected: FAIL.
- [ ] **Step 3: Implement.** Back off on errors with `retry` (1 s default), and log each version applied.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-gateway crates/sekisho-server` — `feat(gateway): gateway agent`.

