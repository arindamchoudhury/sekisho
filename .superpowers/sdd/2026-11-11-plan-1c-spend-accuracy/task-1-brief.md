### Task 1: Prices with four parts

**Files:**
- Create: `crates/sekisho-core/src/pricing.rs`, `crates/sekisho-store/migrations/0004_cache_prices.sql`
- Modify: `crates/sekisho-core/src/lib.rs`, `crates/sekisho-store/src/models.rs`, `src/lib.rs`, `crates/sekisho-server/src/api/models.rs`
- Test: `pricing.rs` unit tests, `crates/sekisho-store/tests/providers_models.rs`, `crates/sekisho-server/tests/api.rs`

**Interfaces:**
- Consumes: plan 1's `MicroUsd`, `ModelName`, `NewModel`, `Model`, `Store::create_model`; plan 1b's `ApiFormat`, `Provider::format`.
- Produces (`sekisho_core::pricing`):
  - `ModelPrices { input: MicroUsd, output: MicroUsd, cache_read: Option<MicroUsd>, cache_write: Option<MicroUsd> }`: an admin's prices, per 1,000,000 tokens.
  - `Rates { input, output, cache_read, cache_write: MicroUsd }`: every price filled in.
  - `ModelPrices::rates(&self, format: ApiFormat) -> Rates`: explicit cache prices win; otherwise the default ratios from Global Constraints.
  - `Usage { input: u64, cache_read: u64, cache_write: u64, output: u64 }`. `input` is the whole prompt, cache reads and writes included (agentgateway's `llm.inputTokens`).
  - `Rates::cost(&self, usage: &Usage) -> MicroUsd`: Σ tokens × rate / 1,000,000, computed in `i128`, rounded half up, saturating at `i64::MAX`.
  - `Measure::{Input, CacheRead, CacheWrite, Output, Catalog}` with `as_str` `input` / `cache_read` / `cache_write` / `output` / `catalog`, `parse`, and `ALL` in that order.
- Produces (`sekisho_store`):
  - `NewModel` and `Model` gain `cache_read_price: Option<MicroUsd>` and `cache_write_price: Option<MicroUsd>`;
  - `Model::prices(&self) -> Option<ModelPrices>`, `None` without input and output prices;
  - `ModelPricing { provider: ProviderName, kind: ProviderKind, format: ApiFormat, prices: Option<ModelPrices> }`;
  - `Store::model_pricing(&self, name: &ModelName) -> Result<Option<ModelPricing>>`, `None` for an unknown model.
- Produces (admin API): model bodies and answers carry `cache_read_price` and `cache_write_price` as USD decimal strings, like `input_price` (`null` when unset).

- [ ] **Step 1: Write the failing tests**

```rust
// pricing.rs
#[test] fn cost_prices_each_kind_of_token() {
    // Rates { input 3_000_000, output 15_000_000, cache_read 300_000, cache_write 3_750_000 }
    // Usage { input 10_000, cache_read 8_000, cache_write 1_000, output 500 }
    // → 1_000×3 + 8_000×0.3 + 1_000×3.75 + 500×15 = 3_000 + 2_400 + 3_750 + 7_500 = MicroUsd(16_650)
}
#[test] fn cost_rounds_half_up() { /* input rate 1: 500_000 tokens → 1; 499_999 → 0 */ }
#[test] fn cache_parts_larger_than_the_input_leave_no_negative_input() {
    /* Usage { input 100, cache_read 200 } at input 1_000_000, cache_read 0 → 0 */
}
#[test] fn default_cache_rates_follow_the_format() {
    // input 3_000_000: Anthropic → read 300_000, write 3_750_000; OpenAi → 1_500_000, 3_000_000;
    // Gemini → 750_000, 3_000_000; explicit cache_read 1 / cache_write 2 win for every format
}
#[test] fn measures_round_trip() { /* every Measure::ALL parses back from as_str; "Input" → None */ }
```

```rust
// providers_models.rs
#[tokio::test] async fn cache_prices_round_trip() {
    // a model on an anthropic provider with 3 / 15 / 0.3 / 3.75 USD → listed with the same four;
    // prices() == Some(ModelPrices { .. }); a model without prices → prices() == None
}
#[tokio::test] async fn cache_prices_need_input_and_output() {
    // cache_read 0.3 without input/output → ["cache_read_price"]; cache_write -1 with them → ["cache_write_price"]
}
#[tokio::test] async fn model_pricing_reads_one_model() {
    // a Bedrock provider on the openai format: model_pricing(name) gives kind Bedrock, format OpenAi and its prices;
    // an unknown name → None
}
```

```rust
// api.rs
#[tokio::test] async fn model_cache_prices_round_trip() {
    // POST /api/v1/models with input "3", output "15", cache_read_price "0.3", cache_write_price "3.75"
    // → 201 with the same strings; GET lists them; cache_read_price "0.3" alone → 422 "cache_read_price";
    // a model without cache prices answers "cache_read_price": null
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core pricing && cargo test -p sekisho-store --test providers_models cache_prices model_pricing && cargo test -p sekisho-server --test api model_cache_prices`
Expected: FAIL to compile (`pricing`, `cache_read_price`, `model_pricing` missing).

- [ ] **Step 3: Implement**
  - **Migration 0004:** adds `cache_read_price_micro_usd` and `cache_write_price_micro_usd` (`bigint`, `CHECK (>= 0)`), plus `CHECK (input_price_micro_usd IS NOT NULL OR (cache_read_price_micro_usd IS NULL AND cache_write_price_micro_usd IS NULL))`.
  - **Validation:** field errors `cache_read_price` and `cache_write_price`: "set input and output prices first", or "must not be negative".
  - **`model_pricing`:** one query joining `models` and `providers`; the format comes from `providers.api_format`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-core && cargo test -p sekisho-store && cargo test -p sekisho-server`
Expected: PASS, plan 1's model tests unchanged.

- [ ] **Step 5: Commit** (after the user's yes):

```bash
git add crates/sekisho-core crates/sekisho-store crates/sekisho-server
git commit -m "feat: four-part model prices"
```

