### Task 7: Many environments, and the docs

**Files:**
- Create: `crates/sekisho-gateway/tests/scale.rs`, `crates/sekisho-e2e/tests/scale.rs`
- Modify: `README.md` (status), `.claude/CLAUDE.md` (status), `.claude/skills/working-with-agentgateway/SKILL.md`

**Interfaces:**
- Consumes: Task 3's `render` and `validate`; the e2e helpers.

- [ ] **Step 1: Write the measurements**

```rust
// crates/sekisho-gateway/tests/scale.rs
#[test] #[ignore] fn render_scales_with_environments() {
    // 1_000 environments × 10 models from 5 providers: print YAML bytes, render and validate times;
    // assert render < 1 s and validate < 5 s (release build); each provider's key appears once.
}
// crates/sekisho-e2e/tests/scale.rs
#[tokio::test] #[ignore] async fn many_environments_add_no_latency() {
    // median of 50 chat requests in one environment; then add 300 environments × 5 models; again in the last one:
    // the median grows < 2 ms; a new environment is still live within 5 s.
}
```

- [ ] **Step 2: Run them**

Run: `cargo test --release -p sekisho-gateway --test scale -- --ignored --nocapture`.
Then, last on a fresh stack (it leaves 300 environments behind):
`cargo test -p sekisho-e2e --test scale -- --ignored --nocapture`, then
`down -v`.
Expected: PASS. Put the numbers in the log and in the design's risk 9.

- [ ] **Step 3: Update the docs**

- `README.md`: the status paragraph, adding open-weight hosts and
  environments that mix providers.
- `.claude/CLAUDE.md`: the status line (plan 1d built).
- The agentgateway skill's proven-behaviour table:
  - the `llm:` block shape;
  - `llm.requestModel` already set for `extAuthz`;
  - `llm.providers` with `defaults.auth`;
  - `baseUrl` refused at load with user info, a query or a fragment;
  - `llm.inputTokens` normalised to include cache tokens;
  - the router's 404.

  Its bump steps also re-check `ClientApi`'s reach table (against
  `CHAT_TRANSLATIONS` and `supported_chat_formats`), the presets (against
  `custom.rs`) and `is_claude`.
- The design's risk 9 and section 11 say what was proved here, and every
  *As built* note goes in place.

- [ ] **Step 4: Run the docs audit**

Run: `bash .claude/skills/auditing-sekisho-docs/audit.sh`
Expected: every decision present; read for contradictions as the skill
says.

- [ ] **Step 5: Commit**

```bash
git add crates/sekisho-gateway/tests/scale.rs crates/sekisho-e2e/tests/scale.rs README.md .claude/CLAUDE.md .claude/skills/working-with-agentgateway/SKILL.md
git commit -m "docs: plan 1d status; agentgateway's llm block in the skill; scale measured"
```

Then the bookkeeping, and the independent review of the whole range, code
and docs.
