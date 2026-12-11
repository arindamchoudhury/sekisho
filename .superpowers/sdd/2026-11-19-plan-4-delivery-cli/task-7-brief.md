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

- [ ] **Step 1: Verify against each tool's source at its pinned version**:
  Gemini CLI's settings keys (`model.name`, `mcpServers`, skills and
  commands folders, extensions at project level), whether its gateway
  mode sends `alt=sse` (D210), each tool's `layering` of user and
  project settings, MCP servers, skills and commands (D214), Qwen Code's
  `modelProviders` shape, how its
  base URL can come from the environment, and what it calls in the
  background. Record each.
- [ ] **Step 2: Write the failing tests**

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
- [ ] **Step 3: Run them to see them fail.**
- [ ] **Step 4: Implement** the proxy on hyper 1 (server on the loopback
  listener, client through the same TLS setup as Task 1), with no body
  buffering.
- [ ] **Step 5: Run the tests** and clippy.
- [ ] **Step 6: Docs** as listed.
- [ ] **Step 7: Commit**

```bash
git add crates/sekisho-cli crates/sekisho-server/src/main.rs docs/cli.md docs/gateway.md
git commit -m "feat(cli): sekisho run, with Gemini CLI and Qwen Code"
```

