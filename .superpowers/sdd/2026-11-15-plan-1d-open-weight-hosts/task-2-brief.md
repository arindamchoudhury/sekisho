### Task 2: Prices by model

**Files:**
- Move: `crates/sekisho-hooks/catalog/agentgateway-v1.7.0.model-catalog.json` → `crates/sekisho-core/catalog/`, and `crates/sekisho-hooks/src/catalog.rs` → `crates/sekisho-core/src/catalog.rs`
- Modify: `crates/sekisho-core/src/pricing.rs`, `crates/sekisho-core/src/formats.rs`, `crates/sekisho-core/src/lib.rs`, `crates/sekisho-hooks/src/lib.rs`, `crates/sekisho-hooks/src/ratelimit.rs`, `crates/sekisho-store/src/models.rs`, `crates/sekisho-gateway/src/snapshot.rs`, `crates/sekisho-gateway/src/render.rs`, `.claude/skills/working-with-agentgateway/SKILL.md` (the catalog's new path)
- Test: `pricing.rs` and `catalog.rs` unit tests, `crates/sekisho-store/tests/providers_models.rs`, `crates/sekisho-hooks/tests/ratelimit.rs`, `crates/sekisho-gateway/tests/render.rs`

**Interfaces:**
- Consumes: Task 1's `is_claude`; plan 1c's `ModelPrices`, `Rates`, `ModelPricing`, `PricedModel`.
- Produces (`sekisho_core`):
  - `pricing::CacheDefaults::{Anthropic, OpenAi, Gemini, InputPrice}` and `CacheDefaults::for_model(kind: ProviderKind, model: &str) -> CacheDefaults`, following the rules in Global Constraints.
  - `ModelPrices::rates(&self, defaults: CacheDefaults) -> Rates`, replacing `rates(ApiFormat)`. Ratios as fractions: Anthropic (1/10, 5/4), OpenAi (1/2, 1), Gemini (1/4, 1), InputPrice (1, 1). Rounded half up as before.
  - `ProviderKind::catalog_key(self) -> Option<&'static str>`: `anthropic`, `openai`, `gcp.gemini`, `aws.bedrock`, `azure`; `None` for OpenAI-compatible.
  - `catalog::rates(catalog_key: &str, defaults: CacheDefaults, model: &str) -> Option<Rates>` and `catalog::knows(catalog_key: &str, model: &str) -> bool` (both input and output prices present).
- Produces (`sekisho_store`): `ModelPricing { provider: ProviderName, kind: ProviderKind, catalog_key: Option<String>, cache: CacheDefaults, prices: Option<ModelPrices> }`. Its `catalog_key` is `kind.catalog_key()` until Task 4 adds providers' own keys.
- Produces (`sekisho_gateway`): `PricedModel { provider, kind, catalog_key: String, model, prices, cache: CacheDefaults }`. Its `catalog_key` is the key the inline catalog files the model under: the kind's own key, or for OpenAI-compatible the provider's name (its `providerOverride`).

- [ ] **Step 1: Write the failing tests**

```rust
// pricing.rs
#[test] fn cache_defaults_follow_the_model() {
    // (Anthropic, "claude-x") → Anthropic; (Bedrock, "us.anthropic.claude-…") → Anthropic;
    // (Bedrock, "amazon.nova-pro") → OpenAi; (Azure, "claude-sonnet") → Anthropic; (Azure, "gpt-5") → OpenAi;
    // (OpenAi, _) → OpenAi; (Gemini, _) → Gemini; (OpenAiCompatible, "claude-lookalike") → InputPrice.
}
#[test] fn default_cache_rates_follow_the_defaults() {
    // input 3_000_000: Anthropic → 300_000 / 3_750_000; OpenAi → 1_500_000 / 3_000_000;
    // Gemini → 750_000 / 3_000_000; InputPrice → 3_000_000 / 3_000_000; explicit 1 / 2 win for each.
}
// catalog.rs (moved tests kept, plus)
#[test] fn the_catalog_is_read_by_key() {
    // rates("togetherai", InputPrice, <a togetherai model in the copy>) is Some, its missing cache prices at input;
    // knows("togetherai", that model); !knows("scaleway", that model); !knows("togetherai", "no-such-model").
}

// crates/sekisho-store/tests/providers_models.rs
#[tokio::test] async fn model_pricing_names_the_cache_defaults_and_catalog_key() {
    // Bedrock model "anthropic.claude-x" → cache Anthropic, catalog_key Some("aws.bedrock");
    // OpenAI-compatible model → cache InputPrice, catalog_key None.
}

// crates/sekisho-hooks/tests/ratelimit.rs
#[tokio::test] async fn an_open_weight_models_cache_reads_cost_its_input_price() {
    // OpenAI-compatible model at $1 / $2, no cache prices; reported input 1_000 with cache_read 600, output 10:
    // charged (400 + 600) × 1 + 10 × 2 = 1_020 micro-USD.
}
```

Update `inline_catalog_carries_cache_rates` (render.rs): an OpenAI-compatible
model's inline `cacheRead` and `cacheWrite` are its input price.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core -p sekisho-store -p sekisho-hooks -p sekisho-gateway`
Expected: compile errors for `CacheDefaults` and `catalog::rates`.

- [ ] **Step 3: Move the catalog and change every caller**

`git mv` both catalog files; the hooks crate no longer has a `catalog`
module. Then fix the callers:
- the rate-limit service uses `catalog::rates(p.catalog_key?, p.cache, model)`;
- the store computes `cache` from the model's kind and name;
- the snapshot and renderer file inline prices under `PricedModel::catalog_key`.

In the skill, the bump steps name the new path.

- [ ] **Step 4: Run every test**

Run: `cargo test --workspace`
Expected: PASS (Docker Desktop running for the store tests).

- [ ] **Step 5: Commit**

```bash
git add crates/sekisho-core crates/sekisho-hooks crates/sekisho-store/src/models.rs crates/sekisho-store/tests/providers_models.rs crates/sekisho-gateway/src crates/sekisho-gateway/tests/render.rs .claude/skills/working-with-agentgateway/SKILL.md
git commit -m "feat: default cache prices follow the model; the catalog copy moves to sekisho-core"
```

