### Task 4: Providers without a route format

**Files:**
- Create: `crates/sekisho-store/migrations/0008_providers_by_model.sql`
- Modify: `crates/sekisho-store/src/providers.rs`, `crates/sekisho-store/src/models.rs`, `crates/sekisho-store/src/environments.rs`, `crates/sekisho-store/src/lib.rs`, `crates/sekisho-core/src/formats.rs` (drop `ProviderKind::formats`), `crates/sekisho-gateway/src/snapshot.rs`, `crates/sekisho-server/src/api/providers.rs`, `crates/sekisho-server/src/api/mod.rs`, `crates/sekisho-e2e/src/lib.rs`, `crates/sekisho-e2e/tests/e2e.rs` (provider bodies without `format`)
- Test: `crates/sekisho-store/tests/providers_models.rs`, `crates/sekisho-store/tests/environments_keys.rs`, `crates/sekisho-server/tests/api.rs`, `crates/sekisho-gateway/tests/snapshot.rs`

**Interfaces:**
- Consumes: Task 1's `HostApis` and `presets`; Task 2's `catalog::knows`; Task 3's `ProviderEntry`.
- Migration 0008 drops `api_format` and its two checks. It adds `apis jsonb`
  (`[{"api": "chat_completions"}, {"api": "messages", "path": "/anthropic/v1/messages"}]`),
  set to `[{"api": "chat_completions"}]` for existing OpenAI-compatible
  rows and `NULL` for every other kind (checked). It also adds
  `catalog_key text` (checked by the pattern; `NULL` unless the kind is
  OpenAI-compatible).
- Produces (`sekisho_store`):
  - `NewProvider { name, kind, base_url, options, credential, allow_private_network, apis: Option<HostApis>, catalog_key: Option<String> }`, with no `format`. `apis` is required for OpenAI-compatible and refused for other kinds; so is `catalog_key`. `NewProvider::keyed` keeps its signature, giving OpenAI-compatible `chat_only()`.
  - `ProviderUpdate` gains `apis: Option<HostApis>` and `catalog_key: Option<Option<String>>`.
  - `Provider` loses `format` and gains `apis: Option<HostApis>` and `catalog_key: Option<String>`.
  - Validation errors in this order: `credential`, `region`, `endpoint`, `base_url`, `apis`, `catalog_key`, then the credential's own fields. `allowed_credentials` depends on the kind alone: Azure takes a key, a service principal or the cloud identity.
  - A `base_url` with user info, a query or a fragment is refused: `use a URL without user name, password, query or fragment`.
  - `create_model`:
    - an OpenAI-compatible model without prices is accepted only when `catalog::knows(provider.catalog_key, name)`; otherwise it gets the old "need prices" errors, which say a preset's catalog doesn't know the model;
    - a `claude*` model on Azure needs a Foundry endpoint (field `name`, the old Foundry message) and an Entra credential (field `name`, the old Entra message). The old rule that an Anthropic-format Azure provider's names start with `claude` is gone.
  - `update_provider` refuses:
    - on Azure, a key credential or a non-Foundry endpoint while the provider has `claude*` models (fields `credential` / `endpoint`, naming the models);
    - a `catalog_key` change that leaves an unpriced model unknown to the catalog (field `catalog_key`, naming the models).
  - `upsert_environment` no longer refuses two providers of one format.
  - `ModelPricing::catalog_key`: for OpenAI-compatible, the provider's own key.
- Produces (`sekisho_gateway`): `ProviderEntry::apis` and `catalog_key` come from the provider. `PricedModel::catalog_key` for OpenAI-compatible is the provider's catalog key, or its name when it has none.
- Produces (admin API):
  - `POST /api/v1/providers` takes `apis` (`[{"api": "...", "path": "..."?}]`), `catalog_key` and `preset` (a `presets` id, which fills in the kind, base URL, APIs and catalog key that aren't given). `format` is now an unknown field (400); an unknown preset is a 400 on `preset`.
  - `PATCH` takes `apis` and `catalog_key` (`null` removes it).
  - Provider bodies drop `format`, and add `apis` (`null` for kinds other than OpenAI-compatible) and `catalog_key`.
  - `GET /api/v1/provider-presets` (admins): `[{"id", "name", "base_url", "apis", "catalog_key"}]` in `PRESETS` order.

- [ ] **Step 1: Write the failing tests**

```rust
// providers_models.rs
#[tokio::test] async fn one_bedrock_or_azure_provider_needs_no_format() { /* Bedrock with access keys, Azure Foundry with a service principal: created, listed without a format */ }
#[tokio::test] async fn an_open_weight_host_declares_its_apis() {
    // apis [chat, messages "/anthropic/v1/messages"] stored and read back; [] / [messages] refused on "apis";
    // apis on a Bedrock provider refused on "apis"; catalog_key "Bad Key" refused on "catalog_key".
}
#[tokio::test] async fn base_urls_with_user_info_query_or_fragment_are_refused() {
    // "https://u:p@h.example/v1", "https://h.example/v1?x=1", "https://h.example/v1#f": field "base_url", value not quoted; also on PATCH.
}
#[tokio::test] async fn a_preset_hosts_model_known_to_the_catalog_needs_no_price() {
    // provider catalog_key "togetherai", model <in the copy>: created without prices; "unknown-model" without prices: refused.
}
#[tokio::test] async fn changing_the_catalog_key_keeps_every_model_priced() {
    // a togetherai-keyed provider with an unpriced catalog model: PATCH catalog_key null, or "mistral": refused on
    // "catalog_key", naming the model; after the model gets prices: accepted.
}
#[tokio::test] async fn claude_on_azure_needs_foundry_and_entra() {
    // Azure OpenAI endpoint + "claude-sonnet": refused; Foundry + key + "claude-sonnet": refused; Foundry + service principal: ok;
    // then PATCH that provider to a key credential, or to an openai.azure.com endpoint: refused, naming claude-sonnet;
    // "gpt-5" on Azure OpenAI with a key: ok.
}
#[tokio::test] async fn migration_0008_keeps_existing_providers() {
    // run migrations 0001–0007 (Migrator with its migrations truncated), insert a Bedrock anthropic-format provider,
    // an Azure openai-format provider and an openai_compatible one with models; run all migrations;
    // all three list, the OpenAI-compatible one with apis [chat] and no catalog key; their models still price.
}
// environments_keys.rs
#[tokio::test] async fn an_environment_mixes_providers_of_one_format() { /* two OpenAI-compatible providers' models in one environment: saved */ }
// snapshot.rs
#[tokio::test] async fn host_apis_and_catalog_keys_reach_the_snapshot() {}
// crates/sekisho-server/tests/api.rs
#[tokio::test] async fn a_preset_fills_in_the_host() {
    // POST {"name":"scw","preset":"scaleway","api_key":"k"} → kind openai_compatible, base_url https://api.scaleway.ai/v1,
    // apis [{"api":"chat_completions","path":null}], catalog_key null; a given base_url wins over the preset's.
}
#[tokio::test] async fn presets_are_listed() { /* 12, in order; non-admin 403 */ }
#[tokio::test] async fn format_is_no_longer_a_provider_field() { /* POST with "format": 400 unknown field */ }
#[tokio::test] async fn a_hosts_apis_can_be_edited() { /* PATCH apis without a credential: 200; re-rendered */ }
```

Update the existing provider tests in `providers_models.rs` and `api.rs` that
name a format (plan 1b's route choice is gone).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-store -p sekisho-server -p sekisho-gateway`
Expected: compile errors for `HostApis` on `NewProvider`, and the
migration test failing on `api_format`.

- [ ] **Step 3: Write migration 0008, then change the store, snapshot and API**

- [ ] **Step 4: Run every test**

Run: `cargo test --workspace`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sekisho-store crates/sekisho-core/src/formats.rs crates/sekisho-gateway/src/snapshot.rs crates/sekisho-gateway/tests/snapshot.rs crates/sekisho-server crates/sekisho-e2e
git commit -m "feat: providers serve every tool; open-weight hosts declare their APIs; host presets"
```

