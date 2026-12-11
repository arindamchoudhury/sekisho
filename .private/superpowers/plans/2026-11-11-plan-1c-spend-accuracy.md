# Plan 1c: Spend accuracy — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Recorded spend stays close to the provider's bill. An admin's four
prices win over agentgateway's catalog whatever model name the provider
reports. A stream that ends early is charged an estimate instead of $0.

**Architecture:**
- **agentgateway reports the counts.** It counts every prompt itself
  (`ai.tokenize`) and sends Sekisho's rate-limit service one descriptor per
  measure (input, cache read, cache write, output, catalog cost) when a
  request ends. Each descriptor's entries are evaluated when the request
  starts; its cost when it ends.
- **A missing output count means the stream ended early.** agentgateway skips
  a descriptor whose cost can't be evaluated, so the output descriptor is
  absent when the provider's usage never arrived. *As found (Task 6):*
  agentgateway v1.7.0 sends no call at all when a request ends without the
  provider's usage; Task 7 has the service record each request's start
  (a sixth descriptor, without a cost, carries the prompt count on the
  request-side call) and estimate a stream whose tally ends unreported.
- **The stream hook tallies the answer.** Sekisho's ext_proc stream hook
  gives each request an ID, passed as ext_proc dynamic metadata (so it
  reaches the descriptors as `extproc.sekisho_request`, never as a header the
  provider sees). It counts the answer text that reaches the client.
- **The rate-limit service charges.** It is the only place that charges: it
  prices with the admin's prices or agentgateway's catalog cost, and for a
  stream that ended early it waits for the tally and charges the estimate.

**Tech Stack:** as plans 1 and 1b (Rust 1.99.1, tokio 1.54.1, tonic 0.14.6,
sqlx 0.9.0, serde_json 1.0.154, testcontainers 0.28.0), plus
`tiktoken = "4.1.2"` (2026-08-13, `default-features = false`,
`features = ["vocab-o200k_base"]`), the tokenizer agentgateway v1.7.0 uses.
PostgreSQL 18. agentgateway v1.7.0 (`26f5aeb`).

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`,
sections 9.3 ("Prices") and 9.6 ("What a request costs", "Charging"), and
section 14's decisions of 2026-11-11. Plan 1
(`2026-11-08-plan-1-governed-gateway-core.md`) and plan 1b for every
interface this plan extends.

**Starting point:** `main` at `9c33781`. It includes plan 1's second-review
fix `5176e5f` (the rate-limit service answers at once and charges on a
task of its own) and this plan's decisions in the docs audit.

**Out of scope:**
- refusing models with no price anywhere (plan 6);
- pre-charging an estimate to shrink the budget overshoot (later release);
- sharing tallies between Sekisho replicas (plan 8: a request's stream hook
  and its rate-limit call must reach the same replica, or tallies move to
  PostgreSQL);
- per-request spend records and a separate "estimated" figure (plan 6's
  FOCUS export).

## Global Constraints

- Everything in plans 1 and 1b still applies:
  - agentgateway unmodified at v1.7.0, every rendered config validated
    against the vendored schema;
  - hooks fail closed;
  - PostgreSQL the only stateful dependency;
  - money in integer micro-USD, prices per 1,000,000 tokens;
  - one provider per API format per environment;
  - a Sekisho token never reaches a provider.
- **Accuracy (decided):** recorded spend stays close to the provider's bill.
  The provider's reported counts always win; an estimate is used only when
  the output count is missing.
- **Prices (decided):**
  - Four parts per model, each in USD per million tokens: `input_price`,
    `output_price`, `cache_read_price`, `cache_write_price`.
  - An admin's prices win over agentgateway's catalog.
  - Cache prices are optional and accepted only with input and output prices
    (our call).
- **Default cache rates** when an admin sets only input and output (our call):
  - Anthropic format: read 0.1, write 1.25 times the input price;
  - OpenAI format: read 0.5, write 1.0 times;
  - Gemini format: read 0.25, write 1.0 times.

  Rates are rounded half up to whole micro-USD.
- **What a request costs (decided; our calls where marked):**
  1. Output count reported, model has an admin price: Sekisho prices the
     reported counts. Uncached input = input − cache read − cache write, never
     below 0.
  2. Output count reported, no admin price: agentgateway's catalog cost
     (our call).
  3. Output count missing and the answer's status is not 2xx: nothing (a
     provider error isn't billed). *From the review:* nor a stream that
     ended before any answer reached the client (agentgateway's own error,
     no status), since ext_proc never sees agentgateway's own answers.
  4. Output count missing otherwise (the stream ended early: Esc, a dropped
     connection, a revocation):
     - input is agentgateway's figure: the provider's if it reported one,
       else its own `tokenize` count;
     - output is the `o200k` count of the answer text that reached the client,
       times agentgateway's Claude factor (1.6 for Claude 4.7 and later, 1.3
       for other Claude models, 1.0 otherwise);
     - priced with the admin's prices, else Sekisho's copy of agentgateway's
       catalog (our call);
     - with no price anywhere: nothing, logged as a warning.
  5. Each request is charged exactly once, and only by the rate-limit
     service; the stream hook only tallies (our call). *Amended 2026-11-11
     (Task 7):* agentgateway v1.7.0 sends no response-side call for a
     stream that ends early, so the service also learns the prompt count
     at the request's start and charges the estimate itself once the
     stream hook's tally ends without a report.
- **Logs:** an estimated charge is logged at `info` with key, model, input
  and output tokens and the micro-USD amount. An unpriced request is logged
  at `warn` with key and model. Never log answer text or provider keys.
- **Catalog copy:** `crates/sekisho-hooks/catalog/agentgateway-v1.7.0.model-catalog.json`
  is agentgateway v1.7.0's `catalog/model-catalog.json` (commit `26f5aeb`),
  byte for byte (784,448 bytes, Git blob `592293c1`; *as built:* the plan first said 817,077, a CRLF checkout's size). Moving the agentgateway pin replaces it
  (Task 6 adds this to the `working-with-agentgateway` skill).
- **Waiting for a tally:** at most 5 s (`TALLY_WAIT`). After that the prompt
  alone is charged and a `warn` is logged. Tallies older than 10 minutes are
  dropped. *Amended (Task 7):* `TALLY_WAIT` is how long, after a stream ends,
  the service waits for agentgateway's report before it estimates; a
  response-side call without an output count and no tally charges the
  prompt at once; a stream that never ends is estimated after 10 minutes.
- **Dependencies:** new versions at least 14 days old, indirect ones in
  `Cargo.lock` too. Any task that changes `Cargo.lock` runs
  `bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
  before its commit and applies the pins it prints.
- **Hygiene:** LF line endings. Never `git add` anything under `.private/`,
  `.superpowers/` or `CLAUDE.local.md`; check
  `git status --short --ignored` before committing.
- **Git:** work and commit directly on `main`, each commit after the user's
  yes; never push.
- **Bookkeeping after every task:**
  - tick its steps here;
  - append to `.superpowers/sdd/2026-11-11-plan-1c-spend-accuracy/progress.md`;
  - keep the plans index row current;
  - add the commit to `CLAUDE.local.md`;
  - add an *As built* note wherever the code differs from this plan.

  When the plan is done, an independent reviewer (fresh context, the most
  capable model) reviews its whole range (the user's standing request).

## Review Focus

1. **A stream cut before any answer text** (the client leaves right after
   the headers): charged its prompt, not $0 and not the full answer. Test:
   `a_stream_cut_before_any_text_is_charged_its_prompt` (Task 5).
2. **A provider error with no usage** (429, 500): charged nothing, though
   agentgateway still reports the prompt count. Test:
   `an_error_answer_is_not_charged` (Task 5).
3. **The tally never arrives** (another replica, a stream hook that failed):
   the charge falls back to the prompt after `TALLY_WAIT`, never waits
   forever, never charges twice. Test:
   `a_missing_tally_charges_the_prompt_after_the_wait` (Task 5; Task 7:
   `a_missing_tally_charges_the_prompt`, `a_late_report_is_not_charged_twice`).
4. **An SSE event split across body chunks:** its text is counted once.
   Test: `split_events_are_counted_once` (Task 4).
5. **A dated model name in the answer** (`gpt-4o-2024-08-06` for `gpt-4o`):
   charged at the admin's price. Tests:
   `a_complete_request_with_an_admin_price_is_priced_by_sekisho` (Task 5),
   `an_admin_price_wins_over_a_dated_model_name` (Task 6).

---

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

- [x] **Step 1: Write the failing tests**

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

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core pricing && cargo test -p sekisho-store --test providers_models cache_prices model_pricing && cargo test -p sekisho-server --test api model_cache_prices`
Expected: FAIL to compile (`pricing`, `cache_read_price`, `model_pricing` missing).

- [x] **Step 3: Implement**
  - **Migration 0004:** adds `cache_read_price_micro_usd` and `cache_write_price_micro_usd` (`bigint`, `CHECK (>= 0)`), plus `CHECK (input_price_micro_usd IS NOT NULL OR (cache_read_price_micro_usd IS NULL AND cache_write_price_micro_usd IS NULL))`.
  - **Validation:** field errors `cache_read_price` and `cache_write_price`: "set input and output prices first", or "must not be negative".
  - **`model_pricing`:** one query joining `models` and `providers`; the format comes from `providers.api_format`.

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-core && cargo test -p sekisho-store && cargo test -p sekisho-server`
Expected: PASS, plan 1's model tests unchanged.

  *As built (2026-11-11):*
  - Two more pricing tests: `cost_saturates` and
    `default_cache_rates_round_half_up`. The default ratios are exact
    fractions (1/10, 5/4, 1/2, 1/4) in integer arithmetic.
  - `model_pricing` reuses the model query (now also selecting
    `p.api_format`).
  - Plan 1's `providers_models_and_environments_round_trip` compares a
    model's exact JSON, so its expectation gains the two new fields as
    `null`. The gateway's snapshot tests build `NewModel`, so the commit
    also takes `crates/sekisho-gateway/tests/snapshot.rs`.

- [x] **Step 5: Commit** (after the user's yes; done as `7b16518`):

```bash
git add crates/sekisho-core crates/sekisho-store crates/sekisho-server crates/sekisho-gateway/tests/snapshot.rs
git commit -m "feat: four-part model prices"
```

### Task 2: Token counting and the catalog copy

**Files:**
- Create: `crates/sekisho-hooks/src/tokens.rs`, `crates/sekisho-hooks/src/catalog.rs`, `crates/sekisho-hooks/catalog/agentgateway-v1.7.0.model-catalog.json`
- Modify: `crates/sekisho-hooks/src/lib.rs`, `crates/sekisho-hooks/Cargo.toml`, `Cargo.toml`, `Cargo.lock`

**Interfaces:**
- Consumes: Task 1's `Rates`, `ModelPrices::rates`; `ProviderKind`, `ApiFormat`.
- Produces (`sekisho_hooks::tokens`):
  - `count_text(text: &str) -> u64`: `o200k_base` `count_with_special_tokens`, as agentgateway counts a text part (`crates/llm/src/tokenizer.rs`);
  - `claude_factor(model: &str) -> f64`: agentgateway's `claude_version` rule, ported exactly. Claude 4.7 or later → 1.6, any other Claude → 1.3, other models → 1.0;
  - `answer_tokens(raw: u64, model: &str) -> u64`: `raw × claude_factor(model)`, rounded.
- Produces (`sekisho_hooks::catalog`): `catalog_rates(kind: ProviderKind, format: ApiFormat, model: &str) -> Option<Rates>`.
  - Provider keys: `anthropic`, `openai`, `gcp.gemini`, `aws.bedrock`, `azure`. `OpenAiCompatible` → `None`.
  - Rates come from `rates.input`, `output`, `cacheRead` and `cacheWrite` (USD-per-million strings).
  - A missing cache rate takes the format's default ratio.
  - The file is parsed once (`LazyLock`, `include_str!`).

- [x] **Step 1: Write the failing tests** (`#[cfg(test)]` in each file)

```rust
// tokens.rs
#[test] fn count_text_counts_o200k_tokens() { /* "hello world" → 2; "" → 0 */ }
#[test] fn claude_versions_scale_like_agentgateway() {
    // copy every case of agentgateway's `claude_versions` test (crates/llm/src/tokenizer.rs at 26f5aeb),
    // mapped to factors; plus "us.anthropic.claude-mock-v1:0" → 1.3, "claude-opus-4-7" → 1.6, "gpt-4o" → 1.0
}
#[test] fn answer_tokens_round() { /* (10, "claude-sonnet-4-5") → 13; (10, "gpt-4o") → 10 */ }
```

```rust
// catalog.rs
#[test] fn catalog_prices_known_models() {
    // (Anthropic, Anthropic, "claude-fable-5") → Rates { 10_000_000, 50_000_000, 1_000_000, 12_500_000 }
    // (OpenAi, OpenAi, "gpt-4o-2024-08-06") → Some(_); (OpenAi, OpenAi, "no-such-model") → None
    // (OpenAiCompatible, OpenAi, "gpt-4o") → None
}
#[test] fn the_copy_is_agentgateways_file() { /* include_str!(..).len() == 784_448, no CR (as built) */ }
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-hooks --lib tokens catalog`
Expected: FAIL to compile.

- [x] **Step 3: Implement**
  - Add `tiktoken` to `[workspace.dependencies]` and to `sekisho-hooks`.
  - Copy the catalog file from agentgateway at `26f5aeb`.
  - Then run `pin-versions.sh --lock --since HEAD` and apply its pins.

- [x] **Step 4: Run the tests and the lockfile check**

Run: `cargo test -p sekisho-hooks --lib && bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
Expected: PASS; "0 break the 14-day rule".

  *As built (2026-11-11):*
  - The copy is agentgateway's committed blob (`git cat-file -p
    592293c1…`, 784,448 bytes, LF). The 817,077 bytes in this plan was the
    size of a Windows checkout with CRLF; the test checks 784,448 and no CR.
  - `gpt-4o-2024-08-06` has no `cacheWrite` in the catalog, so the test
    expects the OpenAI default (the input price, 2.5).
  - `catalog_name(kind)` is a private helper with its own test
    (`every_kind_has_its_catalog_name`).
  - The lock gains `tiktoken` 4.1.2, `ruzstd` 0.9.1 and `twox-hash` 2.1.5;
    `pin-versions.sh --lock` reports 0 under 14 days.

- [x] **Step 5: Commit** (after the user's yes; done as `461c189`):

```bash
git add Cargo.toml Cargo.lock crates/sekisho-hooks
git commit -m "feat(hooks): count tokens and price from a copy of agentgateway's catalog"
```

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

- [x] **Step 1: Write the failing tests**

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

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-gateway`
Expected: FAIL (one descriptor, no `tokenize`).

- [x] **Step 3: Implement**
  - Regenerate the golden file (`SEKISHO_UPDATE_GOLDEN=1`). Its diff may show only the descriptors, `tokenize` and the catalog rates.
  - Break `tokenize` and one descriptor key on purpose to see validation fail, then restore them.

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-gateway && cargo test -p sekisho-server`
Expected: PASS.

  *As built (2026-11-11):*
  - `backend(route, tokenize)` takes whether to count prompts; environment
    routes pass `true`, the bare route `false`. Plan 1's
    `bare_route_skips_the_hooks` now compares the bare backend with the
    first environment's minus `tokenize`.
  - Plan 1's catalog-rate assertions gain the default cache rates; the
    every-kind Azure fixture is OpenAI-format (`PricedModel { format, .. }`).
  - Golden diff: only the five descriptors, `tokenize: true` and the
    catalog's cache rates. Breaking `tokenize` or a descriptor's `cost`
    fails validation (15 tests each).
  - **Bridge until Task 5:** plan 1's rate-limit service charged every
    descriptor's cost, which would add token counts to spend once the
    gateway reports five measures. It now charges only the `catalog`
    measure (or a descriptor without one), as before; test
    `only_the_catalog_measure_is_charged`. Task 5 replaces this. The commit
    also takes `crates/sekisho-hooks`.

- [x] **Step 5: Commit** (after the user's yes; done as `d8ba640`):

```bash
git add crates/sekisho-gateway crates/sekisho-hooks
git commit -m "feat(gateway): report each spend measure and count prompts in agentgateway"
```

### Task 4: Tally the answer in the stream hook

**Files:**
- Create: `crates/sekisho-hooks/src/tally.rs`
- Modify: `crates/sekisho-hooks/src/extproc.rs`, `src/lib.rs`, `crates/sekisho-server/src/main.rs`
- Test: `tally.rs` unit tests, `crates/sekisho-hooks/tests/extproc.rs`

**Interfaces:**
- Consumes: Task 2's `count_text`.
- Produces (`sekisho_hooks::tally`):
  - `Tallies` (`Clone`, shared inside), `Tallies::new()`. The time source is injectable for tests: `Tallies::with_clock(Arc<dyn Fn() -> Instant + Send + Sync>)`.
  - `Tallies::open(&self) -> String`: a new request ID (32 lowercase hex characters). It also drops tallies older than 10 minutes.
  - `set_status(&self, id: &str, status: u16)`, `add(&self, id: &str, tokens: u64)`, `finish(&self, id: &str)`, `discard(&self, id: &str)`.
  - `Tallies::wait(&self, id: &str, timeout: Duration) -> Option<Tally>`: returns (and removes) the tally once finished; `None` after `timeout` or for an unknown ID.
  - `Tally { status: Option<u16>, answer_o200k: u64 }`.
  - `AnswerText::default()`; `AnswerText::push(&mut self, chunk: &[u8]) -> u64` returns the `count_text` of the answer text completed in this chunk. It keeps an unfinished line for the next chunk and accepts `\n` and `\r\n`.
  - Answer text read from each SSE `data:` JSON:
    - Anthropic: `delta.text`, `delta.thinking`, `delta.partial_json`;
    - OpenAI chat: `choices[*].delta.content`, `choices[*].delta.reasoning_content`, `choices[*].delta.tool_calls[*].function.arguments`;
    - OpenAI Responses: `delta` when `type` ends in `.delta`;
    - Gemini: `candidates[*].content.parts[*].text`, and `functionCall.args` as compact JSON.

    Anything else counts 0.
- Produces (`StreamGuard`):
  - New field `tallies: Tallies`.
  - On `RequestHeaders` it opens a tally and answers with `ProcessingResponse.dynamic_metadata` = `{"sekisho_request": <id>}`.
  - On `ResponseHeaders` it records `:status`; on each `ResponseBody` it adds `AnswerText::push`.
  - When the stream ends for any reason (end, error, a refusal or revocation), it calls `finish`.

- [x] **Step 1: Write the failing tests**

```rust
// tally.rs
#[test] fn each_format_yields_its_answer_text() {
    // one event per format/field listed above → push returns count_text of exactly that text
}
#[test] fn split_events_are_counted_once() {
    // an Anthropic content_block_delta "data:" line split mid-JSON over two pushes → total == count_text(text)
}
#[test] fn usage_and_bookkeeping_events_add_nothing() {
    // message_start, message_delta with usage, [DONE], an OpenAI chunk with only usage → 0
}
#[tokio::test] async fn wait_returns_a_finished_tally_once() {
    // open, set_status 200, add 7, finish → wait gives Tally { Some(200), 7 }; a second wait → None
}
#[tokio::test] async fn wait_times_out_without_finish() { /* open, no finish, wait 50 ms → None */ }
#[test] fn old_tallies_are_swept() { /* with_clock: open, advance 11 min, open → the first id is gone */ }
```

```rust
// tests/extproc.rs
#[tokio::test] async fn requests_get_an_id_in_dynamic_metadata() {
    // RequestHeaders with a known key's token → the answer's dynamic_metadata has "sekisho_request", 32 hex chars
}
#[tokio::test] async fn answer_text_is_tallied_when_the_stream_ends() {
    // headers, ResponseHeaders :status 200, two OpenAI chunks "t0 " and "t1 ", then the client ends the stream
    // → tallies.wait(id, 1 s) == Tally { Some(200), count_text("t0 ") + count_text("t1 ") }
}
#[tokio::test] async fn a_revoked_stream_is_tallied_too() {
    // one chunk, revoke the key, next chunk is refused → the tally is finished with the first chunk's tokens
}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-hooks --lib tally && cargo test -p sekisho-hooks --test extproc`
Expected: FAIL to compile.

- [x] **Step 3: Implement.** `sekisho serve` creates one `Tallies` and shares it with `StreamGuard` (and with `Charger` in Task 5).

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-hooks && cargo test -p sekisho-server`
Expected: PASS, plan 1's stream-guard tests unchanged.

  *As built (2026-11-11):*
  - A tally's age counts from its last change (status, chunk or finish),
    not from `open`, so a stream longer than 10 minutes keeps its tally;
    `open` sweeps at most once a minute. `old_tallies_are_swept` also
    checks that a tally touched 5 minutes ago stays.
  - `AnswerText` counts each event's text pieces separately, so the count
    doesn't depend on how the network cut the chunks. A line longer than
    1 MiB (not an answer event) is skipped instead of kept in memory.
  - Only relayed chunks count: the chunk the guard refuses never reaches
    the client. A request refused at its headers gets no tally.
  - The guard finishes the tally from a drop guard (`OpenTally`), so every
    way out (end, error, refusal, a cancelled task) finishes it.
  - `sekisho-hooks` gains the workspace's `prost-types` (for the metadata
    `Struct`) and `rand` (the ID); `Cargo.lock` gains two edges and no new
    package, so the commit also takes `Cargo.lock`.

- [x] **Step 5: Commit** (after the user's yes; done as `b7dc8b3`):

```bash
git add Cargo.lock crates/sekisho-hooks crates/sekisho-server
git commit -m "feat(hooks): tally each answer the stream hook relays"
```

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

- [x] **Step 1: Write the failing tests.** The rig gains a provider and models: `claude-priced` (anthropic, 3 / 15 USD), `gpt-priced` (openai, 3 / 15), `claude-fable-5` (anthropic, no price). Its `req` helper builds one call from measures, a model and a request ID.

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

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-hooks --test ratelimit`
Expected: FAIL to compile (`tallies`, `tally_wait` missing).

- [x] **Step 3: Implement.** Log lines, fields and levels as Global Constraints say.

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-hooks && cargo test -p sekisho-server`
Expected: PASS.

  *As built (2026-11-11):*
  - `an_estimate_without_an_admin_price_uses_the_catalog_copy` expects
    10,800 µUSD (1,000 × 10 + 16 × 50): `claude-fable-5` is Claude 5, so its
    factor is 1.6, not 1.3 as the plan's 10,650 assumed.
  - `a_missing_tally_charges_the_prompt_after_the_wait`: a tally that never
    finishes is charged its prompt after the wait (and dropped); an unknown
    or empty request ID is charged its prompt at once, since Task 4's
    `wait` returns at once for an ID it never opened (another replica).
  - A call is refused whole when any descriptor lacks the charge secret.
    A descriptor without a known `measure` is ignored, so plan 1's
    single-descriptor shape no longer charges.
  - A tally with no status (the answer's headers never arrived) is
    estimated like a 2xx one: the prompt is charged.
  - Reading the model's prices is retried like the budgets; if it keeps
    failing, nothing is charged and an error is logged. An error answer
    ended early is logged at `debug`.
  - `TALLY_WAIT` is `sekisho_hooks::ratelimit::TALLY_WAIT`.

- [x] **Step 5: Commit** (after the user's yes; done as `13a6165`):

```bash
git add crates/sekisho-hooks crates/sekisho-server
git commit -m "feat(hooks): charge admin prices, catalog costs and estimates for streams that end early"
```

### Task 6: Acceptance against agentgateway v1.7.0

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs`, `crates/sekisho-e2e/tests/e2e.rs`, `crates/sekisho-e2e/Cargo.toml`, `.claude/skills/working-with-agentgateway/SKILL.md`, `README.md`
- Bookkeeping (not in Git): this plan, the plans index, the design if anything changed, project memory, `CLAUDE.local.md`

**Interfaces:**
- Consumes: Tasks 1–5; plan 1's and 1b's e2e helpers (`cloud_env`, `messages_request`, `chat_request`, `env_budget`, `wait_spent`, `spent`, `new_key`, `admin`, `unique`).
- Produces:
  - The mock's `x-mock-model: <name>` header makes `/v1/chat/completions` (JSON and stream) report that model name instead of the request's.
  - `sekisho-e2e` gains `sekisho-hooks` as a dev-dependency, for `tokens::count_text` in its bounds.

- [x] **Step 1: Write the tests** (all `#[ignore]`, each in its own `via-…` environment with a $1 budget)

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

  *As found (2026-11-11):* the three estimate tests first charged nothing:
  agentgateway sends no response-side call for a stream that ends early
  (Task 7, added then, fixes it).

- [x] **Step 2: Build the stack and run the new tests**

Run: `docker compose -f e2e/docker-compose.yml up -d --build --wait`, then
`cargo test -p sekisho-e2e -- --ignored --test-threads=1 --nocapture cut_off revocation admin_price`
Expected: PASS.

  RISKS, in the order to check:
  1. **No `sekisho_request` in the descriptors:** agentgateway may name ext_proc metadata differently in CEL. Log the call's entries and check `extproc` in `cel/types.rs`.
  2. **The tally has no text:** compare what the stream hook received with the client's format. agentgateway translates the answer before route-level ext_proc (`process_response` in `proxy/httpproxy.rs`).
  3. **A latency regression from `tokenize`:** `hooks_add_under_5ms_median` now measures prompt counting too, since the bare route doesn't tokenize. It keeps its 5 ms limit. Print both medians and the difference, and record them in the plan as the tokenizer's measured cost.

- [x] **Step 3: Run the whole e2e suite twice and tear down**

Run: `cargo test -p sekisho-e2e -- --ignored --test-threads=1` (twice), then `docker compose -f e2e/docker-compose.yml down -v`
Expected: every test passes both times; no `sekisho-e2e` containers or volumes remain.

- [x] **Step 4: Full verification and docs**

Run: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `bash .claude/skills/auditing-sekisho-docs/audit.sh`.
Expected: clean; all decisions present.

  Then:
  - **`working-with-agentgateway` skill:** add to its proven-behaviour table:
    - descriptor entries are evaluated when the request starts, costs when it ends, and a cost that can't be evaluated skips its descriptor;
    - ~~a dropped stream still sends the response-side call~~ *as found:* it
      sends none (Task 7); a descriptor without a `cost` carries the prompt
      count on the request-side call;
    - request-phase ext_proc dynamic metadata is `extproc.<key>` in CEL;
    - the answer is translated before route-level ext_proc sees it;
    - `ai.tokenize` counts prompts with `o200k`, scaled for Claude.

    Add to its bump steps: replace `crates/sekisho-hooks/catalog/` with the new tag's `catalog/model-catalog.json`.
  - **`README.md`'s status line:** spend is recorded at the admin's prices, and streams that end early are charged an estimate.
  - **Plans index:** this plan "Done" with its commits, and the multi-replica tally note under plan 8.
  - **Project memory and `CLAUDE.local.md`.**

  *As built (2026-11-11):*
  - The three estimate tests first charged nothing: agentgateway sends no
    response-side call for a stream that ends early. Task 7 (added then, the
    user's choice) fixes it; with it, all four tests pass.
  - agentgateway's prompt count is 8 for both "hi" requests (its access
    log's `gen_ai.usage.input_tokens`); for Claude it is already scaled, so
    the Bedrock test uses `CLAUDE_PROMPT = 8`, not 8 × 1.3.
  - Charged: cut-off 924 µUSD (8 × 3 + 60 × 15: agentgateway keeps reading
    the provider after the client hangs up, so the hook counts the whole
    answer, which the provider bills too); revoked 159 (the prompt and the
    3 deltas the client got); Bedrock 1,194; dated model name 0.001001.
  - `hooks_add_under_5ms_median`: medians 8.7 and 9.0 ms without hooks,
    11.4 ms with, so hooks and prompt counting add about 2.5 ms (plan 1:
    1.3 ms for the hooks alone).
  - The suite passed 23/23 twice; `cargo test --workspace` 225 passed;
    audit 80/80.
  - On this machine the e2e image was built from crates vendored on the
    host (Norton's TLS scanning blocks crates.io inside containers); the
    repo's Dockerfile is unchanged.
  - `sekisho-e2e`'s dev-dependency on `sekisho-hooks` adds a `Cargo.lock`
    edge, so the commit takes `Cargo.lock`.

- [x] **Step 5: Commit** (after the user's yes; done as `d4d2451`, after Task 7):

```bash
git add Cargo.lock crates/sekisho-testkit crates/sekisho-e2e e2e .claude/skills/working-with-agentgateway/SKILL.md README.md
git commit -m "test(e2e): streams that end early and dated model names are charged right"
```

### Task 7: Charge streams agentgateway never reports

*Added 2026-11-11 during Task 6, the user's choice; done and committed
before Task 6.* Task 6's e2e tests showed that agentgateway v1.7.0 sends no
response-side rate-limit call for a stream that ends early:
`DropOnLog::drop` (`telemetry/log.rs`) takes the request's LLM record out of
the shared log when the client's response ends, and `AmendOnDrop::drop`
(`llm/mod.rs`) runs later, finds it empty and returns without calling
`amend_tokens`. A descriptor without `cost` is sent on the request-side call
with agentgateway's `tokenize` count (`remoteratelimit.rs`, `build_request`).

**Files:**
- Modify: `crates/sekisho-core/src/pricing.rs`, `crates/sekisho-gateway/src/render.rs` (and its golden file), `crates/sekisho-hooks/src/tally.rs`, `crates/sekisho-hooks/src/ratelimit.rs`
- Test: `pricing.rs` unit tests, `crates/sekisho-gateway/tests/render.rs`, `tally.rs` unit tests, `crates/sekisho-hooks/tests/ratelimit.rs`

**Interfaces:**
- Consumes: Tasks 1–5.
- Produces:
  - `Measure::Prompt` (`"prompt"`), rendered as a sixth descriptor with the
    same entries and no `cost`. Its count on the request-side call is the
    prompt count; on a response-side call it is ignored.
  - `sekisho_hooks::tally`:
    - `Start { key: EnvKeyId, env: EnvName, model: String, usage: Usage }`:
      what agentgateway reported of a request without an output count;
    - `Tallies::start(&self, id, Start) -> Recorded`, with
      `Recorded::{First, Again, Estimated, Unknown}`. `First`: the caller
      watches the stream. `Again`: the new usage replaces the old (a
      response-side call's counts replace the prompt count);
    - `Tallies::reported(&self, id) -> bool`: agentgateway reported the
      output; drops the tally. `false` when Sekisho already estimated it;
    - `Tallies::unreported(&self, id, grace, longest) -> Option<(Start, Tally)>`:
      waits until the stream ends (at most `longest`), then up to `grace`
      for a report, then takes the tally for an estimate and keeps a mark
      that refuses a later report. `None` when a report took it first;
    - `pub const KEEP` (10 minutes).
  - `Charger`:
    - a call whose costed measures (all but `prompt`) are all 0 is the
      request-side call: it records the start, and on `First` spawns the
      watcher;
    - output reported: `reported(id)` first; on `false`, nothing more is
      charged and a `warn` is logged;
    - output missing on a response-side call: `start` with agentgateway's
      counts; `Unknown` (no tally) charges the prompt alone at once, with a
      `warn`;
    - the watcher: `unreported(id, tally_wait, KEEP)`; a status that is not
      2xx charges nothing; otherwise the estimate, priced as in Task 5;
    - `should_rate_limit` hands every call to its own task.

- [x] **Step 1: Write the failing tests**

```rust
// pricing.rs: Measure's round trip covers "prompt"; ALL has six.
// tests/render.rs: descriptors_report_each_measure → six measures; "prompt" has no "cost"; the config validates.
// tally.rs
#[tokio::test] async fn an_unreported_stream_is_taken_after_its_end_and_the_grace() {}
#[tokio::test] async fn a_report_takes_the_tally_first() {}
#[tokio::test] async fn an_estimate_refuses_a_late_report() {}
#[tokio::test] async fn a_stream_that_never_ends_is_taken_after_the_longest_wait() {}
#[test] fn start_records_once_and_replaces_the_usage() {}
// tests/ratelimit.rs: Task 5's estimate tests send agentgateway's request-side call
// (`start`: every costed measure 0, prompt 1_000) and finish the tally; same amounts.
#[tokio::test] async fn a_missing_tally_charges_the_prompt() {
    // response-side call without output, unknown or empty request ID → 3_000 each, at once
}
#[tokio::test] async fn a_late_report_is_not_charged_twice() {
    // start, finish → estimate; then a complete report for the same ID → no more
}
#[tokio::test] async fn a_report_without_output_is_estimated_once_the_stream_ends() {
    // start (prompt 900), response-side input 1_000 without output, finish → 1_000 × 3 + answer, once
}
#[tokio::test] async fn a_complete_request_drops_its_tally() {
    // start, complete report, finish → provider counts once
}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core pricing && cargo test -p sekisho-gateway --test render && cargo test -p sekisho-hooks`
Expected: FAIL to compile (`Measure::Prompt`, `Start`, `Recorded` missing).

- [x] **Step 3: Implement.**

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-core && cargo test -p sekisho-gateway && cargo test -p sekisho-hooks && cargo test -p sekisho-server`
Expected: PASS. Task 6's e2e tests then prove it against agentgateway.

  *As built (2026-11-11):*
  - The watcher takes a stream that never ends after `KEEP` without the
    grace; an ID charged an estimate is remembered for `KEEP`.
  - `wait` stays (tests read finished tallies with it); the charger no
    longer uses it.
  - `a_late_report_is_not_charged_twice` RED with `reported` ignoring the
    estimated mark.
  - D80 is recorded in design 9.6 and section 14, so the commit also takes
    `decisions.tsv`.

- [x] **Step 5: Commit** (after the user's yes; done as `b8b5e45`, before Task 6):

```bash
git add crates/sekisho-core crates/sekisho-gateway crates/sekisho-hooks .claude/skills/auditing-sekisho-docs/decisions.tsv
git commit -m "fix(hooks): charge streams that end early, which agentgateway never reports"
```

## Final review (2026-11-11)

A fresh-context Opus reviewer read `9c33781..d4d2451`: "With fixes", one
Critical, two Important, nine Minor. Fixed test-first in one pass (ledger
`Final:` lines):

- **C1:** the watcher's 10-minute limit ran from the request's start, so a
  stream over 10 minutes was estimated early, its exact report refused, and
  after about 20 minutes charged twice. Now a watched stream counts as
  stalled only after `STALLED` (1 hour) without a change, the sweep keeps
  watched tallies and estimate marks for `STALLED`, and a stall is logged.
- **I1:** a stream with no answer status (agentgateway's own error, such as
  an unreachable provider, which ext_proc never sees) was charged its
  prompt. Now it is charged nothing (D81).
- **I2:** estimates ignored the counts the provider streamed. The stream
  hook now reads usage events (Anthropic, OpenAI chat and Responses,
  Gemini) into the tally, and the estimate prefers them, so a cached prompt
  is priced as cached and a stream whose last usage event got through is
  charged exactly. In the e2e tests both cut-off streams are now charged the
  mock's own counts (3,300 µUSD).
- The ratelimit tests' `settled()` waited no longer than the grace, so some
  "nothing charged" checks were vacuous; it now waits 1 s.

Deferred minors at the time: M1, M2, M4–M9 (ledger); six were fixed on 2026-11-12 (below). Committed as `7c073e7`.

### Minors fixed (2026-11-12, the user's choice)

- **M6:** the mock streams `/v1/messages` like Anthropic (with
  `x-mock-error-after`); four e2e tests cover Claude Code's path: cut off,
  revoked, complete (agentgateway reports `message_delta`'s final count), and
  ended by a provider error. That last one confirmed the reviewer's
  suspicion: agentgateway reports `message_start`'s output count (1). Such a
  report is now treated as stale and estimated from the answer the client
  got (3,300 µUSD in the test, was 3,015).
- **M8:** a finished tally no rate-limit call claimed goes after a minute.
- **M1:** each tally has its own wake-up signal.
- **M4:** a request-side prompt count never replaces a response-side call's
  counts.
- **M7 (part):** `delta.reasoning` (OpenRouter, vLLM) is counted.
- **M2:** a request-side call with no tally here is logged at debug.

Left deferred: M5 and M9 (filed under plan 8), M7's Gemini JSON array (filed under plan 4).
E2e 27/27 twice. Committed as `7f4b4d1`.
