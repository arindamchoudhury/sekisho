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

- [ ] **Step 1: Write the failing tests** (`#[cfg(test)]` in each file)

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
#[test] fn the_copy_is_agentgateways_file() { /* include_str!(..).len() == 817_077 */ }
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-hooks --lib tokens catalog`
Expected: FAIL to compile.

- [ ] **Step 3: Implement**
  - Add `tiktoken` to `[workspace.dependencies]` and to `sekisho-hooks`.
  - Copy the catalog file from agentgateway at `26f5aeb`.
  - Then run `pin-versions.sh --lock --since HEAD` and apply its pins.

- [ ] **Step 4: Run the tests and the lockfile check**

Run: `cargo test -p sekisho-hooks --lib && bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
Expected: PASS; "0 break the 14-day rule".

- [ ] **Step 5: Commit** (after the user's yes):

```bash
git add Cargo.toml Cargo.lock crates/sekisho-hooks
git commit -m "feat(hooks): count tokens and price from a copy of agentgateway's catalog"
```

