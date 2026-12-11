### Task 5: Charge what each request costs

**Files:**
- Modify: `crates/sekisho-hooks/src/ratelimit.rs`, `crates/sekisho-server/src/main.rs`
- Test: `crates/sekisho-hooks/tests/ratelimit.rs`

**Interfaces:**
- Consumes:
  - Task 1's `Store::model_pricing`, `ModelPrices::rates`, `Usage`, `Rates::cost` and `Measure`;
  - Task 2's `catalog_rates` and `answer_tokens`;
  - Task 4's `Tallies::wait` and `discard`.
- Produces:
  - `Charger` gains `tallies: Tallies` and `tally_wait: Duration` (`TALLY_WAIT` = 5 s in `sekisho serve`).
  - A call is one request: its descriptors carry the same `env`, `key`, `secret`, `model` and `request` entries, and each a `measure` with its `hits_addend`.
  - Calls whose descriptors all have a zero cost (the request-side call) still charge nothing.
  - Then the five cases in Global Constraints ("What a request costs"); absent measures count 0. Each case charges every applicable budget, as plan 1 does (per budget, with retries).

- [ ] **Step 1: Write the failing tests.** The rig gains a provider and models: `claude-priced` (anthropic, 3 / 15 USD), `gpt-priced` (openai, 3 / 15), `claude-fable-5` (anthropic, no price). Its `req` helper builds one call from measures, a model and a request ID.

```rust
#[tokio::test] async fn a_complete_request_with_an_admin_price_is_priced_by_sekisho() {
    // claude-priced: input 10_000, cache_read 8_000, cache_write 1_000, output 500, catalog 999_999
    // → each budget 16_650 µUSD (the catalog cost is ignored)
}
#[tokio::test] async fn a_complete_request_without_an_admin_price_is_charged_the_catalog_cost() {
    // claude-fable-5: input 1_000, output 10, catalog 4_500 → 4_500
}
#[tokio::test] async fn an_unpriced_request_is_not_charged() { /* unknown model, no catalog measure → 0 */ }
#[tokio::test] async fn a_stream_that_ends_early_is_charged_an_estimate() {
    // gpt-priced; tally: status 200, 40 tokens, finished; measures: input 1_000 only → 1_000×3 + 40×15 = 3_600
}
#[tokio::test] async fn a_claude_estimate_scales_the_answer() {
    // claude-priced; tally 100 tokens; input 1_000 → 3_000 + 130×15 = 4_950
}
#[tokio::test] async fn an_estimate_without_an_admin_price_uses_the_catalog_copy() {
    // claude-fable-5; tally 10; input 1_000 → 1_000×10 + 13×50 = 10_650
}
#[tokio::test] async fn a_stream_cut_before_any_text_is_charged_its_prompt() {
    // gpt-priced; tally status 200, 0 tokens; input 1_000 → 3_000
}
#[tokio::test] async fn an_error_answer_is_not_charged() { /* tally status 429; input 1_000 → 0 */ }
#[tokio::test] async fn a_missing_tally_charges_the_prompt_after_the_wait() {
    // tally_wait 200 ms, no tally for the id; input 1_000 → 3_000, after at least 200 ms
}
#[tokio::test] async fn a_complete_request_drops_its_tally() {
    // complete gpt-priced request, then finish its tally → charged once; Tallies::wait(id) == None
}
```

Update plan 1's rate-limit tests to the new call shape. `charge_records_exact_cost` becomes a catalog-measure case.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-hooks --test ratelimit`
Expected: FAIL to compile (`tallies`, `tally_wait` missing).

- [ ] **Step 3: Implement.** Log lines, fields and levels as Global Constraints say.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-hooks && cargo test -p sekisho-server`
Expected: PASS.

- [ ] **Step 5: Commit** (after the user's yes):

```bash
git add crates/sekisho-hooks crates/sekisho-server
git commit -m "feat(hooks): charge admin prices, catalog costs and estimates for streams that end early"
```

