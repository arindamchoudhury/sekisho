### Task 3: Render prompt counting and per-measure spend reports

**Files:**
- Modify: `crates/sekisho-gateway/src/render.rs`, `src/snapshot.rs`, `tests/golden/basic.yaml`
- Test: `crates/sekisho-gateway/tests/render.rs`, `tests/snapshot.rs`

**Interfaces:**
- Consumes: Task 1's `Measure`, `ModelPrices`, `Model::prices`.
- Produces:
  - `PricedModel { provider, kind, format: ApiFormat, model, prices: ModelPrices }`, replacing `input`/`output`.
  - **Backends:** every environment backend's `ai` block gets `"tokenize": true`. The bare route's backend doesn't, so plan 1's `hooks_add_under_5ms_median` measures prompt counting together with the hooks (design 9.6, "Overshoot").
  - **Spend reports:** `remoteRateLimit.descriptors` becomes five descriptors, one per `Measure::ALL` in order, each `type: tokens`.
    - Entries, in order: `env` (as before), `key` (`extauthz.key`), `secret` (as before), `model` (`llm.requestModel`), `request` (`default(extproc.sekisho_request, "")`), `measure` (the measure's name as a CEL string).
    - Costs: input `llm.inputTokens`; cache_read `llm.cachedInputTokens`; cache_write `llm.cacheCreationInputTokens`; output `llm.outputTokens`; catalog `int(llm.cost.total * 1000000.0 + 0.5)`.
  - **Inline catalog:** each entry's rates gain `cacheRead` and `cacheWrite`, from `prices.rates(format)`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn descriptors_report_each_measure() {
    // basic(): 5 descriptors; measure entry values "\"input\"" … "\"catalog\""; entry keys in the order above;
    // request value `default(extproc.sekisho_request, "")`; output cost `llm.outputTokens`;
    // catalog cost `int(llm.cost.total * 1000000.0 + 0.5)`; validate(&y) == Ok(())
}
#[test] fn environment_backends_tokenize() {
    // every_kind with bare_route: every environment route's backend ai.tokenize == true; the bare route's has none
}
#[test] fn inline_catalog_carries_cache_rates() {
    // an anthropic-format priced model at 3 / 15: rates {input "3", output "15", cacheRead "0.3", cacheWrite "3.75"};
    // an openai-format one with explicit cache_read 0.1: cacheRead "0.1", cacheWrite "3"
}
```

Update plan 1's `spend_is_charged_to_the_key_extauthz_verified` to the new entries. The snapshot test's `PricedModel`s carry `ModelPrices`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-gateway`
Expected: FAIL (one descriptor, no `tokenize`).

- [ ] **Step 3: Implement**
  - Regenerate the golden file (`SEKISHO_UPDATE_GOLDEN=1`). Its diff may show only the descriptors, `tokenize` and the catalog rates.
  - Break `tokenize` and one descriptor key on purpose to see validation fail, then restore them.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-gateway && cargo test -p sekisho-server`
Expected: PASS.

- [ ] **Step 5: Commit** (after the user's yes):

```bash
git add crates/sekisho-gateway
git commit -m "feat(gateway): report each spend measure and count prompts in agentgateway"
```

