### Task 3: Render Bedrock and Azure backends

**Files:**
- Modify: `crates/sekisho-gateway/src/snapshot.rs`, `src/render.rs`
- Test: `crates/sekisho-gateway/tests/render.rs`, `tests/snapshot.rs`

**Interfaces:**
- Consumes: Task 1's types; plan 1's `render`, `validate`, `RenderOptions`.
- Produces: `ModelRoute { format, provider, kind, base_url, options: ProviderOptions, credential: ProviderCredential, models }` (the `api_key: String` field is gone; `Debug` still hides the credential). `build_snapshot` takes `format` from `Provider::format` and the credential from `Store::provider_credential`, cached per provider as plan 1 cached keys.
- Rendering rules (each checked against the vendored v1.7.0 schema):
  - Provider blocks:
    - Bedrock: `{"bedrock": {"region": <region>}}`.
    - Azure: `{"azure": {"resourceName", "resourceType": "openAI" | "foundry", "projectName"?}}`, taken from the `AzureEndpoint`.
  - `backendAuth` per credential:
    - `Key(k)`: `{"key": k}`, as in plan 1.
    - `AwsAccessKeys`: `{"aws": {"accessKeyId", "secretAccessKey", "sessionToken"?}}`.
    - `AzureClientSecret`: `{"azure": {"explicitConfig": {"clientSecret": {"tenant_id", "client_id", "client_secret"}}}}`.
    - `CloudIdentity` on Bedrock: `{"aws": {}}`.
    - `CloudIdentity` on Azure: `{"azure": {"implicit": {}}}`.

    These are always rendered explicitly, because with `hostOverride` agentgateway v1.7.0 does not add its default cloud auth (`proxy/httpproxy.rs`).
  - Default path prefix when `base_url` has no path: `/` for Bedrock and Azure. Their upstream paths are absolute: `/model/{id}/converse`, `/openai/v1/chat/completions`, `/api/projects/{project}/openai/v1/...` and `/anthropic/v1/messages`.
  - Inline catalog keys: `aws.bedrock` for Bedrock and `azure` for Azure. These are agentgateway's provider names, `NAME` in `crates/llm/src/{bedrock,azure}.rs`.
  - Route format and `ai.routes` come from the provider's format. A Bedrock provider set to `openai` renders under `/env/<env>/openai` with the OpenAI endpoints. An Azure provider set to `anthropic` renders under `/env/<env>/anthropic` with the Anthropic endpoints.

- [ ] **Step 1: Write the failing tests** (`render.rs`; extend `fixtures::every_kind` with an environment `cloud-team` holding a Bedrock route (Anthropic format, AWS keys) and an Azure route (OpenAI format, cloud identity), and keep plan 1's `basic` golden file unchanged):

```rust
#[test] fn bedrock_and_azure_render_their_provider_blocks() {
    // cloud-team-anthropic backend ai.provider == {"bedrock": {"region": "us-east-1"}}
    // cloud-team-openai backend ai.provider == {"azure": {"resourceName": "my-resource", "resourceType": "openAI"}}
    // the same route with endpoint "https://my-foundry.services.ai.azure.com/api/projects/team-project" renders
    //   {"azure": {"resourceName": "my-foundry", "resourceType": "foundry", "projectName": "team-project"}}
    // catalog keys include "aws.bedrock" and "azure" for priced models of those kinds
    // validate(&yaml) == Ok(())
}
#[test] fn each_credential_renders_its_backend_auth() {
    // Key → {"key": "..."}; AwsAccessKeys{.., session_token: Some} → {"aws": {"accessKeyId", "secretAccessKey", "sessionToken"}};
    // AzureClientSecret → {"azure": {"explicitConfig": {"clientSecret": {"tenant_id", "client_id", "client_secret"}}}};
    // Bedrock CloudIdentity → {"aws": {}}; Azure CloudIdentity → {"azure": {"implicit": {}}}; each validates.
}
#[test] fn cloud_identity_gets_explicit_auth_even_with_a_base_url() {
    // Bedrock CloudIdentity with base_url "http://mock:8000": hostOverride "mock:8000", pathPrefix "/",
    // backendAuth == {"aws": {}}; Azure the same with {"azure": {"implicit": {}}}.
}
#[test] fn routes_follow_the_provider_format() {
    // Bedrock with format OpenAi renders "<env>-openai" with ai.routes for chat completions and responses;
    // Azure Foundry with format Anthropic and a service principal renders "<env>-anthropic" with ai.routes
    // for messages and count_tokens, the foundry provider block, and validates.
}
```

  In `tests/snapshot.rs`, `build_snapshot` over a store holding a Bedrock
  provider with AWS keys yields a `ModelRoute` whose credential equals the
  stored one and whose format is the provider's.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-gateway`
Expected: FAIL (the new fixture routes render as plan 1's kinds, or don't compile).

- [ ] **Step 3: Implement** the rules above in `render.rs` (`backend`, `default_path_prefix`, `catalog`) and `snapshot.rs`. Remove Task 1's temporary skip of non-`Key` credentials.

  *From Task 1 and 2 (2026-11-10):* Task 1's skip covers every Bedrock and
  Azure route, not only non-`Key` credentials; remove it whole, with the
  gateway test `bedrock_and_azure_wait_for_their_backends`, and replace
  `render.rs`'s placeholder Bedrock and Azure provider blocks. Remove the
  `#[ignore]` on `sekisho-server`'s
  `switching_to_cloud_identity_republishes_without_the_key` and run it in
  Step 4.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-gateway && cargo test -p sekisho-server`
Expected: PASS; the golden file is unchanged (`git diff --exit-code crates/sekisho-gateway/tests/golden`).

- [ ] **Step 5: Commit** (after the user's yes, on `main`):

```bash
git add crates/sekisho-gateway
git commit -m "feat(gateway): render Bedrock and Azure backends"
```

