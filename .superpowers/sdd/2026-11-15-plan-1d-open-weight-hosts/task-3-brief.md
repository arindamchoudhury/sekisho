### Task 3: One `llm:` block

**Files:**
- Modify: `crates/sekisho-gateway/src/snapshot.rs`, `crates/sekisho-gateway/src/render.rs`
- Replace: `crates/sekisho-gateway/tests/golden/` (the basic golden config)
- Test: `crates/sekisho-gateway/tests/render.rs` (rewritten for the new shape), `crates/sekisho-gateway/tests/snapshot.rs`

**Interfaces:**
- Consumes: Task 1's `HostApis`; Task 2's `PricedModel`; plan 1b's `ProviderCredential`, `ProviderOptions`; `Store::provider_with_credential`.
- Produces (`sekisho_gateway`):
  - `ProviderEntry { name: ProviderName, kind: ProviderKind, base_url: Option<String>, options: ProviderOptions, credential: ProviderCredential, apis: HostApis, catalog_key: Option<String> }`. Its `Debug` shows only the credential's kind. Until Task 4, `apis` is `chat_only()` for OpenAI-compatible providers, and `catalog_key` is `None`.
  - `ModelEntry { env: EnvName, model: ModelName, provider: ProviderName }`.
  - `GatewaySnapshot { providers: Vec<ProviderEntry>, models: Vec<ModelEntry>, priced_models: Vec<PricedModel>, hooks: HookTargets }`. `providers` is sorted by name and holds only providers some environment uses, each read once with its credential. `models` is sorted by environment name, then the environment's own order. `EnvRoutes` and `ModelRoute` are gone.
  - `render(&GatewaySnapshot, &RenderOptions) -> String` (signature unchanged), giving the shape in Global Constraints. `pub const MODEL_ROUTE_RULE: &str` holds the rule's CEL text.
  - Header names used by Task 5: `x-sekisho-env` and `x-sekisho-model`, added to the hook request.
- The bare route (`bare_route`) stays a hook-free top-level route to the provider of the first model entry whose kind is OpenAI or OpenAI-compatible. It renders as an ordinary route with an `ai` backend, as today.

- [ ] **Step 1: Write the failing render tests**

```rust
#[test] fn basic_matches_golden_and_schema() { /* two environments, three models, two providers; golden file; validate() Ok */ }
#[test] fn each_provider_is_written_once() {
    // 3 environments each listing 2 models of provider p (key "k-unique-1"): llm.providers.len() == 1,
    // YAML contains "k-unique-1" exactly once; 6 model entries each naming {reference: p}.
}
#[test] fn model_entries_match_their_environment() {
    // id "<env>/<model>", name model, matches [{headers:[{name:"x-sekisho-env", value:{exact: env}}]}],
    // requestHeaders.remove == ["x-sekisho-env"]; order: env name, then the environment's own model order.
}
#[test] fn client_headers_never_choose_the_environment() {
    // extAuthz addRequestHeaders x-sekisho-env and x-sekisho-model are the CEL in Global Constraints
    // (from the path and llm.requestModel, never request.headers); the transformation sets x-sekisho-env
    // from the path and the metadata sekisho_env likewise.
}
#[test] fn charges_read_the_environment_from_metadata() {
    // every remoteRateLimit descriptor's env entry is "metadata.sekisho_env"; key/person from extauthz.*.
}
#[test] fn only_two_queries_pass_the_rule() {
    // the authorization rule is exactly MODEL_ROUTE_RULE, which contains 'request.method == \'POST\''
    // and '([?]beta=true|[?]alt=sse)?$'.
}
#[test] fn client_credentials_are_removed_before_the_provider() {
    // transformations.request.remove == ["authorization", "x-api-key", "api-key", "x-goog-api-key"].
}
#[test] fn each_kind_renders_its_provider_block() {
    // anthropic / openAI / gemini; custom {providerOverride: <name>, formats:[{type: completions},
    //   {type: messages, path: "/anthropic/v1/messages"}, {type: responses}]} from HostApis;
    // bedrock params.awsRegion; azure params azureResourceName/azureResourceType (openAI | foundry)/azureProjectName;
    // every provider params.tokenize == true; the whole config validates.
}
#[test] fn built_in_kinds_get_their_base_path() {
    // anthropic base "https://proxy.example.com" → baseUrl "https://proxy.example.com:443/v1";
    // openai "http://h:8000/v1/" → "http://h:8000/v1"; gemini/bedrock/azure "http://mock:8000" → "http://mock:8000";
    // no base URL → no baseUrl.
}
#[test] fn base_urls_render_without_user_info_query_or_fragment() {
    // "https://u:p@h.example/v1?x=1#f" (a row saved before Task 4) → "https://h.example:443/v1".
}
#[test] fn each_credential_renders_its_auth() { /* defaults.auth: key / aws keys (+session token) / azure clientSecret / aws {} / azure implicit */ }
#[test] fn cloud_credentials_never_render_for_other_kinds() { /* as plan 1b: the schema refuses the block */ }
#[test] fn bare_route_skips_the_hooks() { /* routes[0] "bare-openai": no extAuthz/remoteRateLimit/extProc, no tokenize */ }
#[test] fn an_environment_without_models_renders_no_entries() {}
// kept, adapted: hooks_fail_closed_by_default, fail_open_option_switches_modes, each_hook_fails_open_on_its_own,
// mutation_is_rejected_by_schema, validation_errors_never_echo_config_values, render_is_deterministic,
// usd_strings_are_exact, debug_output_hides_provider_keys, descriptors_report_each_measure,
// spend_is_charged_to_the_key_extauthz_verified, descriptors_name_the_person, inline_catalog_carries_cache_rates.
```

In `snapshot.rs`: `snapshot_reflects_the_store` (each provider once, an entry per
environment and model, the environment's order kept) and
`a_credential_renders_with_the_settings_saved_with_it` (kept).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-gateway`
Expected: compile errors for `ProviderEntry` and `ModelEntry`.

- [ ] **Step 3: Implement `build_snapshot` and `render` for the new shape**

Keep the one-read-per-provider rule (`provider_with_credential`, cached by
id). Build `baseUrl` from the parsed parts only (`Upstream`). Delete the
per-route renderer, except the `ai` backend that the bare route still
needs.

- [ ] **Step 4: Run the tests to see them pass**

Run: `cargo test -p sekisho-gateway`
Expected: PASS.

- [ ] **Step 5: Validate the golden config with the skill's script, and once more with one field broken**

Run: `bash .claude/skills/working-with-agentgateway/validate.sh crates/sekisho-gateway/tests/golden/<basic>.yaml`
Expected: `VALID`. Then rename `pathPrefix` to `pathPrefx` in a scratch
copy and run it again. Expected: a schema error.

- [ ] **Step 6: Run plans 1, 1b, 1c and 2's end-to-end suites on the new shape**

Run, with Docker Desktop and the offline image build that
`CLAUDE.local.md` describes for this machine:
`docker compose -f e2e/docker-compose.yml up -d --no-build --wait`, then
`cargo test -p sekisho-e2e -- --ignored --test-threads=1`, then
`docker compose -f e2e/docker-compose.yml down -v`.
Expected: 39 passed. A test that fails only because the router now answers
an unlisted model with its own 404 (not the old authorization rule's 403)
is updated to expect 404 and to still assert that nothing reached the
mock. Note each such change in the log. The spike put credentials on each
model entry; this shape puts them on the provider (`defaults.auth`). If
the mock doesn't see the provider's credential, stop and ask the user,
since D138 rests on it.

- [ ] **Step 7: Commit**

```bash
git add crates/sekisho-gateway crates/sekisho-e2e/tests/e2e.rs
git commit -m "feat(gateway): one llm block serves every environment's model routes"
```

