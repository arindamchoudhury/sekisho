### Task 16: Delivery and `sekisho connections`

**Files:**
- Create: `crates/sekisho-cli/src/commands/connections.rs`
- Modify: `crates/sekisho-catalog/src/delivery.rs`,
  `crates/sekisho-server/src/api/delivery.rs`,
  `crates/sekisho-cli/src/adapters/*.rs`,
  `crates/sekisho-cli/src/commands.rs`,
  `crates/sekisho-cli/src/commands/{use_,status}.rs`,
  `crates/sekisho-cli/src/{config.rs,install/lock.rs}`,
  `crates/sekisho-server/src/main.rs`, `Makefile` (its `--help` check)
- Test: the adapter tests, `crates/sekisho-server/tests/delivery.rs`,
  `crates/sekisho-cli/tests/connections.rs` (new)
- Docs: `docs/{cli,mcp,api}.md`

**Interfaces:**
- Changes: `McpEndpoint { url: String, client_ids:
  BTreeMap<String, String> }`, keyed by adapter name, replaces the single
  `client_id`, since each tool now has its own. `Delivery.mcp` is `Some`
  when the environment has any remote server or agent.
- Produces (D272): `sekisho connections [list]`, `sekisho connections connect
  <env> <server> [--no-browser]` and `sekisho connections disconnect
  <env> <server>`, with `--json` for `list`.

Rules:
- Each adapter writes the endpoint as `sekisho-<env>`. It adds its client
  ID only if the tool's MCP config takes one, and `x-sekisho-tool` only if
  it takes headers (D273). No file gets a token. Read each tool's config
  at the version pinned in `e2e/tools.Dockerfile`, and record in the
  ledger which field it uses, or that there isn't one (this answers the
  second half of risk 3).
- **How a tool signs in (D280):** `tool`, through the tool's own browser
  sign-in, or `cli`, through the bridge. `sekisho use --mcp-sign-in
  auto|tool|cli` chooses, and `use` and `status` say which one is used
  and why.
  - `auto` (the default) uses `cli` with `SEKISHO_KEY`, or over SSH
    (`SSH_CONNECTION` or `SSH_TTY` is set, which `Vars` now reads).
    Otherwise it uses `tool`.
  - The signed lock keeps the choice for each environment, so a folder
    used both over SSH and locally doesn't switch back and forth. Later
    installs keep it until `--mcp-sign-in` is given. With `SEKISHO_KEY`,
    an install always uses `cli`, which isn't kept (D276). A lock from
    before this has no choice, so `auto` decides.
  - If Task 17 shows that a tool can't finish its own sign-in, its adapter
    always uses `cli`, so no tool is left without MCP.
- **With `cli`,** the adapter writes a local MCP server, `sekisho-<env>`,
  that runs `sekisho mcp <env> --tool <name>`, with the same path to
  `sekisho` that `apiKeyHelper` uses. No URL, client ID or header is
  written, so switching modes replaces the whole entry. The bridge needs
  `SEKISHO_URL`, `SEKISHO_KEY`, `SEKISHO_RUN_URL`, `SEKISHO_RUN_KEY` and
  any config folder variable the CLI reads. On Linux it also needs what
  Secret Service uses (`DBUS_SESSION_BUS_ADDRESS`, `XDG_RUNTIME_DIR`).
  Tools that filter their servers' environment (Codex and Gemini CLI)
  get these **by name, never by value**, as plan 4 does for local
  servers. A variable that isn't set must not arrive empty. Codex names
  only variables it can pass, and Gemini CLI names only ones that are set
  when `use` runs, or says to run `use` again.
- The server still reads the old `client_id`, so an older delivery
  document doesn't break the CLI.
- A remote server that the endpoint carries is never also written as a
  server of its own. One that a plugin brings is a separate server, and
  it is still skipped as before.
- `use` and `status` list the servers that still need connecting, with
  the command to run. They never block on it. In CI (`SEKISHO_KEY`),
  nothing is said about connections.

- [ ] **Step 1:** Write the failing tests:
  - for each of the eight adapters, in both scopes: the exact endpoint
    written, its client ID and header or their absence, and no token.
    Two environments give two endpoints. Uninstalling one keeps the
    other;
  - for each adapter, with `cli`: the exact entry, and the variables it
    names. **No written file, lock or output holds a key or a run
    secret.** Switching each way leaves nothing of the other mode;
  - `auto`: a plain terminal, each SSH variable, and a key. A kept choice
    wins over SSH in both directions, the flag changes it, a key isn't
    kept, and an older lock still works;
  - an environment with nothing to serve gets `mcp: null` and no
    endpoint. When its last server is removed, the next `use` removes
    the endpoint;
  - an old-format document is read;
  - the CLI's three commands, their JSON, an unknown server, and
    connecting without a browser;
  - `use` and `status` name a server that isn't connected.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3: Docs.** Where each tool's endpoint goes and how it signs
  in, and the new commands with examples. Remove the statements that the
  endpoint doesn't exist yet.
- [ ] **Step 4:** Run the workspace tests, and the CLI's on Linux. Ask,
  then commit: `feat(cli): deliver the MCP endpoint and manage connections`

