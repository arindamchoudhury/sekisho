### Task 6: Claude Code, and `use`, `uninstall`

**Files:**
- Create: `crates/sekisho-cli/src/adapters/claude_code.rs`,
  `crates/sekisho-cli/src/commands/use_.rs`,
  `crates/sekisho-cli/src/commands/uninstall.rs`
- Modify: `crates/sekisho-server/src/main.rs` (`use`, `uninstall`)
- Test: `crates/sekisho-cli/tests/claude_code.rs`,
  `crates/sekisho-cli/tests/no_tokens.rs`
- Docs: `docs/cli.md` (`use` and `uninstall`: targets, `--global`,
  `--dry-run`, `--yes`, `--force`, `--dir`; the `+ ~ - !` list; what
  happens to files you own; the lock file; several environments in one
  folder: they add up, each tool's models come from one (`--models`),
  and a name two environments deliver differently refuses the install;
  a project install beside a global one, and what each tool takes from
  which;
  what Claude Code gets and where, with the warning that a committed
  `.claude/settings.json` setting the same keys wins for teammates);
  `docs/environments-and-keys.md` (the default models now reach tools);
  `README.md` (status)

**What it writes** (D193; project paths, `--global` under
`$CLAUDE_CONFIG_DIR` or `~/.claude`, and `~/.claude.json` for user MCP
servers):
- `.claude/settings.local.json` keys: `apiKeyHelper` (`"<sekisho> token"`),
  `model`, `env.ANTHROPIC_BASE_URL` (`<gateway_url>/anthropic`), the
  model variables of D193, `env.CLAUDE_CODE_API_KEY_HELPER_TTL_MS`;
  only from Claude Code's model environment (D216), and only when it
  has an `anthropic` default (else skipped: "the environment has no
  model the Anthropic API reaches");
- local MCP servers in `.mcp.json` `mcpServers.<name>` (`command`,
  `args`, `env`; values from the person as `${VAR}`), and
  `enabledMcpjsonServers` for those names in
  `.claude/settings.local.json`; from plan 5, the environment's endpoint
  as `mcpServers.sekisho-<env>` (`type: http`, `url`,
  `oauth.clientId`; D216);
- skills in `.claude/skills/<name>/`;
- prompts in `.claude/commands/<name>.md`;
- plugins in the environment's marketplace `.sekisho/claude-plugins/<env>/`
  (`.claude-plugin/marketplace.json` named `sekisho-<env>`, each plugin
  under `plugins/<name>/`), `extraKnownMarketplaces.sekisho-<env>` with a
  directory source, and `enabledPlugins["<name>@sekisho-<env>"]: true`.

**Its `layering`** (D214; from Claude Code's `settings`, `mcp` and
`skills` docs, read 2026-11-19): models from the project, since local
settings override user settings key by key and D193 writes every model
variable, so none falls through from a global install; MCP servers from
both, the project's on a name both define (local, then project, then
user scope); skills from both, the **global** one on a name both define
(personal over project); plugins from both, never by name (each
environment's marketplace is `sekisho-<env>`); prompts (`.claude/commands`)
from both, the winner of a shared name confirmed in Step 1.

- [ ] **Step 1: Verify against Claude Code's docs** (`settings`,
  `settings-reference`, `env-vars`, `mcp`, `skills`, `plugin-marketplaces`,
  `plugins/marketplace-reference`) the directory source's JSON shape in
  `extraKnownMarketplaces`, that `enabledMcpjsonServers` applies from the
  local file, `CLAUDE_CODE_SUBAGENT_MODEL`'s precedence, whether `env`
  merges per variable across scopes, and the layering above (commands of
  the same name in `~/.claude/commands` and `.claude/commands`); record
  them.
- [ ] **Step 2: Write the failing tests** (`claude_code_gets_models_and_the_helper`,
  `its_plugins_are_a_marketplace`, `no_anthropic_default_skips_models`,
  `a_global_install_honours_claude_config_dir`,
  `a_global_skill_of_the_same_name_is_named_as_winning` (D214: global env
  b and project env a both deliver skill `deploy`; `use`'s notice says
  the session runs b's), `a_second_environment_adds_no_model_settings`
  (D216: env b after env a writes its skills, MCP servers and its own
  marketplace, and no `apiKeyHelper`, `model` or `env` key; with
  `--models`, b's model keys replace a's), and in `no_tokens.rs`
  `no_tool_file_holds_a_token`: every adapter's render of a fixture
  delivery, made with a session token and with `SEKISHO_KEY` set, holds
  neither; it grows with each adapter task).
- [ ] **Step 3: Run them to see them fail.**
- [ ] **Step 4: Implement** the adapter and the commands: `sekisho use
  <env> [--target <tool>,…] [--models] [--global] [--dir <path>]
  [--dry-run] [--yes] [--force]`. Without `--target`, the detected
  tools; none detected is an error listing `--target` values. The
  notices (each tool's model environment when it changed or the folder
  holds several, D216; the other scope, D214) are printed after the
  list. `uninstall [<env>…]` removes the named environments from the
  folder (or `--global`), or every one when none is named.
- [ ] **Step 5: Run the tests** and clippy; by hand, with Claude Code
  installed here: `sekisho use <env> --target claude-code` against a local
  `serve` and agentgateway, then `claude -p "say hi"`.
- [ ] **Step 6: Docs** as listed.
- [ ] **Step 7: Commit**

```bash
git add crates/sekisho-cli crates/sekisho-server/src/main.rs docs/cli.md docs/environments-and-keys.md README.md
git commit -m "feat(cli): sekisho use and uninstall, with Claude Code"
```

