### Task 12: Acceptance end to end, with the real tools

**Files:**
- Create: `e2e/tools.Dockerfile` (Node 22 on Debian trixie, the eight
  tools by `npm install -g` at the pins chosen in Step 1, `uv` and
  `pipx` at pinned versions, `git`, and the `sekisho` binary copied from
  the e2e image), `crates/sekisho-e2e/tests/delivery.rs`
- Modify: `e2e/docker-compose.yml` (a `tools` service, idle, on the
  stack's network), `crates/sekisho-testkit` (the mock model serves an
  npm registry and a Python simple index with publish times, and records
  each request's query and whether its body held a test's marker),
  `Makefile` (`images` builds the tools image),
  `crates/sekisho-e2e/src/lib.rs` (helpers that run a command in the
  tools container), `crates/sekisho-auth` and
  `crates/sekisho-server/src/config.rs` (an `e2e`-build-only
  `SEKISHO_E2E_ACCESS_TOKEN_SECONDS`, refused by a plain build like
  `SEKISHO_E2E_BARE_ROUTE`)
- Docs: `docs/README.md` (what is proven end to end now: each tool
  through the gateway; the "not yet proven" list); `README.md` (status
  paragraph); `docs/cli.md` (the tool versions proven);
  `docs/testing-on-linux.md` and `docs/testing-on-linux-by-hand.md` (the
  tools image)

**Tests**, each tool run non-interactively in the `tools` container after
`sekisho use` against the stack (most with `SEKISHO_KEY`; one with a
session signed in through the device flow and kept in memory by
`sekisho run`, since Docker's default seccomp profile blocks keyutils):
- `claude_code_calls_its_default_model` (`claude -p`), and with a small
  model, that the background calls use it;
- `codex_calls_through_the_responses_route` (`codex exec --profile
  sekisho-<env>`), proving plan 1's untested Responses route with a real
  client;
- `gemini_cli_calls_through_the_gemini_route` (`sekisho run gemini-cli --
  -p …`), recording whether it sends `alt=sse` (D210);
- `opencode_kilo_pi_qwen_and_copilot_call_their_defaults`, each through
  `sekisho run`;
- for each: the mock received the environment's default model on the
  expected route, no request carried a Sekisho token upstream, and the
  spend was charged to the key's owner or the signed-in person;
- `a_session_outlives_its_access_token` (`sekisho run` with
  `SEKISHO_E2E_ACCESS_TOKEN_SECONDS=20`, two requests 30 s apart);
- `a_budget_refusal_reaches_each_tool` (risk 5): each tool's output on a
  429 `budget_exhausted`, recorded; a tool that hides Sekisho's message
  gets D209's follow-up;
- `local_servers_hold_to_the_applied_time` (D200): the command `use`
  wrote for an `npx` and a `uvx` server, run in the container against the
  mock registries, installs the dependency version published before the
  entry's applied time, not the newer one;
- `an_apm_plugin_reaches_claude_code` (a plugin packed with `apm pack`,
  from plan 3's fixtures): its command and agent load (`claude -p
  "/<plugin>:<command>"` reaches the mock with the command's text);
- `a_quarantine_reaches_the_machine`: quarantine a skill, `status` names
  it, the next `use` removes it;
- `status_reports_unmanaged_mcp_servers`;
- `instructions_reach_every_tool` (D220, D222): an environment with an
  instruction holding a run-unique marker; after `use`, each of the
  eight tools' first model request reaches the mock with the marker in
  its system or developer text (the mock records whether a request
  carried the marker, never the body), the repository's own `AGENTS.md`
  in the fixture folder still reaches Claude Code, Codex and OpenCode
  (its own marker too), and no root instruction file changed;
- `two_environments_in_one_folder` (D215, D216): `use a`, then `use b`
  with another skill and a local MCP server, into Claude Code: `claude
  -p` reaches a's default model, b's skill and server load (`claude mcp
  list`), and the spend is charged to a; `use b --models` moves the
  next call to b's default; a `use` of an environment delivering a's
  skill with other content exits 3 and writes nothing.

- From Task 8 (2026-11-27), checks with the real tools: Copilot CLI
  loads an `applyTo: "**"` instruction at session start, not only once a
  file is touched; it expands `${NAME:-}` in `.mcp.json` (written in
  Claude Code's form); its base URLs `…/anthropic` and `…/openai/v1` with
  `COPILOT_PROVIDER_API_KEY`; Codex's `--profile` with `auth.command` on
  Windows (`sekisho` resolved on `PATH`).
- [ ] **Step 1: Choose the tools' versions**: for each package, the
  newest release at least 14 days old (`npm view <pkg> time --json`);
  write them into `e2e/tools.Dockerfile` and this plan.
- [ ] **Step 2: Write the tests** (they fail: no tools image).
- [ ] **Step 3: Build the stack** (`make images`, then `docker compose -f
  e2e/docker-compose.yml up -d --wait`; the e2e image built offline with
  vendored crates as `CLAUDE.local.md` says, the tools image from npm).
  Docker Desktop's memory is limited: run nothing else.
- [ ] **Step 4: Run** `cargo test -p sekisho-e2e -- --ignored
  --test-threads=1` twice; every earlier e2e test still passes.
  Fix what fails, test first; a tool fact that differs from an adapter
  is fixed in that adapter with an *As built* note.
- [ ] **Step 5: Docs** as listed, and the design's risks 5 and 8 updated
  with what was proved (a private note, not committed).
- [ ] **Step 6: Commit**

```bash
git add e2e/tools.Dockerfile e2e/docker-compose.yml crates/sekisho-testkit crates/sekisho-e2e crates/sekisho-auth crates/sekisho-server/src/config.rs Makefile docs/README.md README.md docs/cli.md docs/testing-on-linux.md docs/testing-on-linux-by-hand.md
git commit -m "test(e2e): every release 1 coding tool through the gateway, set up by sekisho use"
```

Then the independent review (Global Constraints) of the whole range.
