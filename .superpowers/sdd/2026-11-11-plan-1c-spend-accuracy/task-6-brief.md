### Task 6: Acceptance against agentgateway v1.7.0

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs`, `crates/sekisho-e2e/tests/e2e.rs`, `crates/sekisho-e2e/Cargo.toml`, `.claude/skills/working-with-agentgateway/SKILL.md`, `README.md`
- Bookkeeping (not in Git): this plan, the plans index, the design if anything changed, project memory, `CLAUDE.local.md`

**Interfaces:**
- Consumes: Tasks 1–5; plan 1's and 1b's e2e helpers (`cloud_env`, `messages_request`, `chat_request`, `env_budget`, `wait_spent`, `spent`, `new_key`, `admin`, `unique`).
- Produces:
  - The mock's `x-mock-model: <name>` header makes `/v1/chat/completions` (JSON and stream) report that model name instead of the request's.
  - `sekisho-e2e` gains `sekisho-hooks` as a dev-dependency, for `tokens::count_text` in its bounds.

- [ ] **Step 1: Write the tests** (all `#[ignore]`, each in its own `via-…` environment with a $1 budget)

```rust
#[tokio::test] #[ignore] async fn a_cut_off_stream_is_charged_an_estimate() {
    // mock provider (openai_compatible, 3 / 15): stream 20 chunks at 100 ms; read 5 content chunks; drop.
    // Lower bound: prompt 8 tokens (agentgateway's count of one "hi" message: 1 + 4 + 3) at 3,
    //   plus count_text of the 5 deltas read at 15.
    // Upper bound: the same prompt plus count_text of all 20 deltas at 15.
    // Spend reaches a value within these bounds within 10 s, where plan 1 charged $0.
}
#[tokio::test] #[ignore] async fn a_stream_cut_by_revocation_is_charged_an_estimate() { /* as above; revoke after 3 deltas */ }
#[tokio::test] #[ignore] async fn a_cut_off_bedrock_stream_is_charged_an_estimate() {
    // Bedrock with AWS keys (plan 1b's helpers), 3 / 15; Claude factor 1.3 on the prompt and the answer bounds
}
#[tokio::test] #[ignore] async fn an_admin_price_wins_over_a_dated_model_name() {
    // built-in openai provider on the mock; model gpt-4o priced 1 / 1 USD; one complete request with
    // x-mock-model: gpt-4o-2024-08-06 → spend "0.001001" (1_000 prompt + 1 answer token at the admin's price),
    // not agentgateway's catalog price for the dated name
}
```

  Plan 1's spend tests (`spend_equals_catalog_price`, `budget_refuses_next_request_with_message`, plan 1b's Bedrock and Azure spend tests) must still pass unchanged: complete requests are charged exactly once.

- [ ] **Step 2: Build the stack and run the new tests**

Run: `docker compose -f e2e/docker-compose.yml up -d --build --wait`, then
`cargo test -p sekisho-e2e -- --ignored --test-threads=1 --nocapture cut_off revocation admin_price`
Expected: PASS.

  RISKS, in the order to check:
  1. **No `sekisho_request` in the descriptors:** agentgateway may name ext_proc metadata differently in CEL. Log the call's entries and check `extproc` in `cel/types.rs`.
  2. **The tally has no text:** compare what the stream hook received with the client's format. agentgateway translates the answer before route-level ext_proc (`process_response` in `proxy/httpproxy.rs`).
  3. **A latency regression from `tokenize`:** `hooks_add_under_5ms_median` now measures prompt counting too, since the bare route doesn't tokenize. It keeps its 5 ms limit. Print both medians and the difference, and record them in the plan as the tokenizer's measured cost.

- [ ] **Step 3: Run the whole e2e suite twice and tear down**

Run: `cargo test -p sekisho-e2e -- --ignored --test-threads=1` (twice), then `docker compose -f e2e/docker-compose.yml down -v`
Expected: every test passes both times; no `sekisho-e2e` containers or volumes remain.

- [ ] **Step 4: Full verification and docs**

Run: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `bash .claude/skills/auditing-sekisho-docs/audit.sh`.
Expected: clean; all decisions present.

  Then:
  - **`working-with-agentgateway` skill:** add to its proven-behaviour table:
    - descriptor entries are evaluated when the request starts, costs when it ends, and a cost that can't be evaluated skips its descriptor;
    - a dropped stream still sends the response-side call;
    - request-phase ext_proc dynamic metadata is `extproc.<key>` in CEL;
    - the answer is translated before route-level ext_proc sees it;
    - `ai.tokenize` counts prompts with `o200k`, scaled for Claude.

    Add to its bump steps: replace `crates/sekisho-hooks/catalog/` with the new tag's `catalog/model-catalog.json`.
  - **`README.md`'s status line:** spend is recorded at the admin's prices, and streams that end early are charged an estimate.
  - **Plans index:** this plan "Done" with its commits, and the multi-replica tally note under plan 8.
  - **Project memory and `CLAUDE.local.md`.**

- [ ] **Step 5: Commit** (after the user's yes):

```bash
git add crates/sekisho-testkit crates/sekisho-e2e e2e .claude/skills/working-with-agentgateway/SKILL.md README.md
git commit -m "test(e2e): streams that end early and dated model names are charged right"
```
