### Task 6: Acceptance against agentgateway

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs` (the mock model), `crates/sekisho-e2e/src/lib.rs`
- Create: `crates/sekisho-e2e/tests/hosts.rs`

**Interfaces:**
- Consumes: everything above, through the admin API and the gateway.
- The mock gains these endpoints, each recorded like the others:
  - `POST /v1/responses`: plain, and streamed `response.output_text.delta` events ending in `response.completed` with usage;
  - `POST /anthropic/v1/messages`, answered like `/v1/messages`;
  - `POST /v1/messages/count_tokens`: `{"input_tokens": 1000}`;
  - Gemini: `POST /v1beta/models/{model_action}`, which answers `:generateContent`, `:streamGenerateContent` (SSE with `alt=sse`, `usageMetadata` in each chunk, `finishReason` on the last) and `:countTokens`;
  - `POST /v1beta/openai/chat/completions`, Gemini's OpenAI-compatible endpoint, answered like `/v1/chat/completions`;
  - `x-mock-cached: N`: N of the 1,000 prompt tokens are cache reads, in each format's own convention: chat `prompt_tokens_details.cached_tokens` within `prompt_tokens`; Messages `cache_read_input_tokens` beside `input_tokens = 1000 − N`; Responses `input_tokens_details.cached_tokens`; Gemini `cachedContentTokenCount`.

  The module comment lists them.

- [ ] **Step 1: Write the acceptance tests (`hosts.rs`, each `#[ignore]` like the others)**

Every test checks what reached the mock: the path, the provider's
credential, and no `sek_` or session token in any header. Charges are
compared exactly, in micro-USD, through the budget the test sets.

```rust
#[tokio::test] #[ignore] async fn a_chat_only_host_serves_every_tool() {
    // OpenAI-compatible provider, apis [chat] (Scaleway's shape), model qwen-mock $1/$2:
    // Claude Code Messages plain + streamed, Codex Responses plain + streamed, Chat Completions plain:
    // all reach /v1/chat/completions with Bearer <host key>; each charged exactly.
}
#[tokio::test] #[ignore] async fn a_host_that_speaks_messages_gets_them_unchanged() {
    // apis [chat, messages "/anthropic/v1/messages"]: Claude Code reaches /anthropic/v1/messages; Codex reaches /v1/chat/completions.
}
#[tokio::test] #[ignore] async fn a_host_that_speaks_responses_gets_them_unchanged() { /* Codex reaches /v1/responses, plain and streamed */ }
#[tokio::test] #[ignore] async fn claude_and_an_open_weight_model_share_an_environment() {
    // one environment: claude-mock (Anthropic provider) and qwen-mock (OpenAI-compatible): Claude Code reaches both,
    // each with its own provider's credential (x-api-key vs Bearer).
}
#[tokio::test] #[ignore] async fn two_providers_of_one_format_share_an_environment() { /* the lifted limit: two OpenAI-compatible hosts, distinct keys */ }
#[tokio::test] #[ignore] async fn cached_tokens_are_charged_by_each_hosts_rules() {
    // model at input $1, cache_read $0.10, output $2; x-mock-cached: 600; 20 output tokens:
    // Messages → chat (translated), Messages passthrough, Responses passthrough, Responses → chat:
    // each charged 400×1 + 600×0.1 + 20×2 = 500 micro-USD.
}
#[tokio::test] #[ignore] async fn a_cut_off_translated_stream_is_charged_an_estimate() {
    // Claude Code stream to a chat-only host with x-mock-cached: 600, hang up after 5 deltas: charged between the prompt's
    // cost and the full answer's (assert_between, as plan 1c), never the cached tokens twice.
}
#[tokio::test] #[ignore] async fn the_gemini_route_reaches_gemini() {
    // Gemini provider at the mock: generateContent plain (exact charge), streamGenerateContent?alt=sse, countTokens (not charged);
    // upstream path /v1beta/models/<model>:<action>, the provider key in x-goog-api-key, no sek_ anywhere.
}
#[tokio::test] #[ignore] async fn claude_code_reaches_a_gemini_model() { /* Messages → /v1beta/openai/chat/completions */ }
#[tokio::test] #[ignore] async fn codex_gets_a_clear_answer_for_claude() { /* Responses for claude-mock: 400 api_not_served; nothing reached the mock */ }
#[tokio::test] #[ignore] async fn an_unlisted_model_is_refused_by_sekisho() {
    // another environment's model and an unknown name: the same 404 body; nothing reached the mock.
}
#[tokio::test] #[ignore] async fn spoofed_headers_cannot_cross_environments() {
    // env-a's key, x-sekisho-env: env-b and x-sekisho-model: <env-b's model>, path /env/env-a/…: 404, nothing reached the mock;
    // env-a's own model with the spoofed headers: served by env-a's provider credential, charged to env-a.
}
#[tokio::test] #[ignore] async fn a_query_never_carries_a_token_to_a_provider() {
    // ?key=<sek_>, ?%6Bey=<sek_>, ?alt=sse&key=<sek_>, ?foo=1 on the Gemini and OpenAI routes: 403, nothing reached the mock;
    // ?beta=true on Messages and ?alt=sse on streamGenerateContent: served.
}
#[tokio::test] #[ignore] async fn count_tokens_is_never_charged() {
    // Anthropic provider (passed through to /v1/messages/count_tokens) and a chat-only host (agentgateway answers): budget unchanged after 6 s.
}
#[tokio::test] #[ignore] async fn one_bedrock_provider_serves_every_tool() {
    // one Bedrock provider with access keys: Claude Code (Messages), Codex (Responses) and Chat Completions for its models,
    // all signed (AWS4-HMAC-SHA256) and charged.
}
#[tokio::test] #[ignore] async fn one_azure_provider_serves_gpt_through_both_openai_apis() { /* key credential; chat + responses; charged */ }
#[tokio::test] #[ignore] async fn a_preset_hosts_model_is_charged_the_catalog_price() {
    // togetherai preset, base URL pointed at the mock with allow_private_network, a model the catalog prices, no admin price:
    // charged the catalog's rates for the reported usage.
}
```

- [ ] **Step 2: Build the stack and run the new tests**

Run: the stack as in Task 3, Step 6, then
`cargo test -p sekisho-e2e --test hosts -- --ignored --test-threads=1`.
Expected: all pass. A failure that is agentgateway's behaviour, not
Sekisho's, goes in the log with what was found and how the plan changes,
as plan 1c Task 7 did. Ask the user before changing a decision.

- [ ] **Step 3: Run every end-to-end suite, twice**

Run: `cargo test -p sekisho-e2e -- --ignored --test-threads=1`, twice, then
`docker compose -f e2e/docker-compose.yml down -v`.
Expected: every test passes both times (39 earlier plus this task's). Record
the counts in the log.

- [ ] **Step 4: Commit**

```bash
git add crates/sekisho-testkit/src/main.rs crates/sekisho-e2e
git commit -m "test(e2e): open-weight hosts, mixed providers and the Gemini route"
```

