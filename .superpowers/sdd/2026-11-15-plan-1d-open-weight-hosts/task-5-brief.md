### Task 5: `extAuthz` checks the model

**Files:**
- Modify: `crates/sekisho-store/src/keys.rs` (`EnvAccess`, `auth_snapshot`), `crates/sekisho-hooks/src/cache.rs`, `crates/sekisho-hooks/src/authz.rs`, `crates/sekisho-e2e/tests/e2e.rs` (statuses now Sekisho's)
- Test: `crates/sekisho-hooks/tests/authz.rs`, `crates/sekisho-hooks/tests/cache.rs`, `crates/sekisho-store/tests/environments_keys.rs`

**Interfaces:**
- Consumes: Task 1's `ClientApi::of_route` and `reaches`; Task 3's `x-sekisho-model` header.
- Produces (`sekisho_store`): `EnvAccess` gains `models: Vec<EnvModel>`, where `EnvModel { name: ModelName, kind: ProviderKind }` is read in `auth_snapshot`'s transaction. A model's kind and name never change, so `ChangeKind::Environments` still covers every change to these lists.
- Produces (`sekisho_hooks`):
  - `CachedEnvironment` gains `models: HashMap<String, ProviderKind>`;
  - `pub const ROUTE_MODEL_HEADER: &str = "x-sekisho-model"`;
  - the hook reads its own request path through `ClientApi::of_route`, then refuses as Global Constraints' table says, in that order. The hook's doc comment says where the environment and model headers come from (agentgateway's CEL on the client's path and `llm.requestModel`, overwriting any client copy).
  - The 400's message lists the APIs that do reach the model, from `reaches`.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-hooks/tests/authz.rs (a helper sends the env and model headers and a model path)
#[tokio::test] async fn a_model_the_environment_lists_is_allowed() {}
#[tokio::test] async fn a_model_outside_the_environment_is_not_found() {
    // model of another environment vs a name Sekisho doesn't have: both 404, bodies byte for byte equal
    // apart from the model name; no x-sekisho-model header: 404 model_not_found.
}
#[tokio::test] async fn responses_cannot_reach_claude_on_anthropic_or_foundry() {
    // /openai/v1/responses for an Anthropic-kind model and for Azure "claude-sonnet": 400 api_not_served,
    // message names "Chat Completions API" and "Anthropic Messages API"; /openai/v1/chat/completions: allowed.
}
#[tokio::test] async fn the_gemini_api_reaches_only_gemini_models() { /* gemini path for an OpenAI model: 400; for a Gemini model: allowed */ }
#[tokio::test] async fn a_path_that_is_no_model_endpoint_is_refused() { /* GET-style /openai/v1/models: 404 not_found */ }
#[tokio::test] async fn the_model_check_comes_after_access() { /* a key for env b, unlisted model, env a: 403 wrong_environment, not 404 */ }
#[tokio::test] async fn a_used_up_budget_still_refuses_a_listed_model() { /* 429 as before */ }
// cache.rs
#[tokio::test] async fn the_cache_holds_each_environments_models() { /* reload after an environment's models change */ }
// environments_keys.rs
#[tokio::test] async fn the_auth_snapshot_lists_each_environments_models() { /* names in order, with provider kinds */ }
```

Update the existing authz tests to send the model header and a model path.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-hooks -p sekisho-store`
Expected: compile errors for `EnvModel` and `ROUTE_MODEL_HEADER`.

- [ ] **Step 3: Implement the snapshot field, the cache and the checks**

- [ ] **Step 4: Run every test**

Run: `cargo test --workspace`
Expected: PASS.

- [ ] **Step 5: Update the e2e assertions that now meet Sekisho's answer first**

In `e2e.rs`, `only_model_calls_reach_the_provider`,
`unlisted_model_never_reaches_the_provider` and
`encoded_paths_cannot_cross_environments` expect Sekisho's 404 where the
authorization rule or the router answered before. Each still asserts that
nothing reached the mock. These run in Task 6.

*Carried from Task 3:* `wait_route_at` (`crates/sekisho-e2e/src/lib.rs`)
takes any refusal whose body has a `"reason"` key to mean the hook doesn't
take the key yet, and keeps probing (with a model nothing lists). So the
`model_not_found`, `api_not_served` and `not_found` bodies must have no
`"reason"` key, or every e2e test that waits for an environment times
out. `unlisted_model_never_reaches_the_provider` already expects 404 since
Task 3 (the router's); with Task 5 it is Sekisho's, so also assert the
body's `"error": "model_not_found"`.

- [ ] **Step 6: Commit**

```bash
git add crates/sekisho-store/src/keys.rs crates/sekisho-store/tests/environments_keys.rs crates/sekisho-hooks crates/sekisho-e2e/tests/e2e.rs
git commit -m "feat(hooks): extAuthz refuses a model the environment or the client's API can't reach"
```

