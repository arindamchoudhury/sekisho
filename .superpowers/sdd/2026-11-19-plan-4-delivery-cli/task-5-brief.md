### Task 5: Local MCP servers on machines

**Files:**
- Create: `crates/sekisho-cli/src/install/launch.rs`
- Test: `crates/sekisho-cli/tests/launch.rs`
- Docs: `docs/catalogs.md` (how a local server is started on machines:
  the cutoff per runner, registries, configuration values from the
  person's environment variables, and the runners without a cutoff)

**Interfaces:**
- `launch::local_servers(d: &Delivery) -> (Vec<LocalServer>,
  Vec<Warning>)`: one per local MCP server entry (Obot's `npx`, `uvx`,
  `containerized` runtimes) and per plugin MCP server outside Claude
  Code (which runs plugins' servers itself); `LocalServer { name,
  command, args, env: Vec<(String, EnvValue)>, applied_at }` with
  `EnvValue::{Literal(String), FromUser(String)}` (a configuration field
  the person sets in their own environment, written in each tool's
  reference syntax, `${VAR}` or `{env:VAR}`); remote MCP servers wait for
  plan 5's endpoint.
- The cutoff (D200), the registries (D199) and `docker run --rm -i
  <image>@<digest>` for containers (never a tag).

- [ ] **Step 1: Verify each runner's cutoff option** in its own docs or
  source at a version at least 14 days old: npm's `--before` (also for
  `npm exec`), uv's `--exclude-newer` (RFC 3339 accepted), pip's
  `--uploaded-prior-to` and the pip that `pipx run` uses, and that
  `bunx`, `pnpm dlx` and `yarn dlx` have only relative ages. Record each
  in an *As built* note with its version.
- [ ] **Step 2: Write the failing tests** (`npx_gets_the_applied_time`,
  `uvx_gets_exclude_newer`, `runners_without_a_cutoff_warn_once`,
  `registries_reach_each_server`, `images_run_by_digest_only`,
  `config_values_come_from_the_persons_environment`,
  `sensitive_values_are_never_written`).
- [ ] **Step 3: Run them to see them fail.**
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run the tests** and clippy.
- [ ] **Step 6: Docs** as listed.
- [ ] **Step 7: Commit**

```bash
git add crates/sekisho-cli docs/catalogs.md
git commit -m "feat(cli): local MCP servers with publish-time cutoffs and package registries"
```

