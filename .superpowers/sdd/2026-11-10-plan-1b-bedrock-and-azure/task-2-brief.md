### Task 2: Admin API for the new providers

**Files:**
- Modify: `crates/sekisho-server/src/api/providers.rs`
- Test: `crates/sekisho-server/tests/api.rs`

**Interfaces:**
- Consumes: Task 1's `NewProvider`, `ProviderUpdate`, `ProviderCredential`, `ProviderOptions`, `CredentialKind`, `ApiFormat::parse`, `AzureEndpoint::parse`.
- Produces:
  - `POST /api/v1/providers` accepts these fields:
    - `name`, `kind`, `base_url?`, `allow_private_network?` (default `false`);
    - `format?`: required for Bedrock and Azure, otherwise defaulting to the kind's only format;
    - `region?` (Bedrock) and `endpoint?` (Azure);
    - exactly one credential shape:
      - `api_key`;
      - `aws_access_key_id` with `aws_secret_access_key` and an optional `aws_session_token`;
      - `azure_tenant_id` with `azure_client_id` and `azure_client_secret`;
      - `"cloud_identity": true`.

    No credential, or two shapes, is a 422 on field `credential`.
  - Answers (create, list, get, `PATCH`) add `format`, `credential` (the shape's name), `allow_private_network` and the kind's setting (`region`, or `endpoint` in its canonical form). No secret, AWS access key ID or Entra client ID ever appears.
  - `PATCH /api/v1/providers/{name}` takes the same settings and credential fields, plus `allow_private_network`; absent fields stay as they are. It merges the settings given with the stored ones before calling `update_provider`. `kind`, `format` and `name` are unknown fields there (400).

- [ ] **Step 1: Write the failing tests**

```rust
#[tokio::test] async fn bedrock_and_azure_providers_round_trip() {
    // POST bedrock {format:"anthropic", region:"us-east-1", aws_access_key_id:"AKIAEXAMPLE0000001",
    //   aws_secret_access_key:"aws-secret"} → 201 {format:"anthropic", credential:"aws_access_keys", region:"us-east-1",
    //   allow_private_network:false}
    // POST azure {format:"openai", endpoint:"https://my-resource.openai.azure.com/", cloud_identity:true} → 201
    //   {format:"openai", credential:"cloud_identity", endpoint:"https://my-resource.openai.azure.com"}
    // POST azure {format:"anthropic", endpoint:"https://my-foundry.services.ai.azure.com/api/projects/team",
    //   azure_tenant_id, azure_client_id, azure_client_secret:"sp-secret"} → 201 {credential:"azure_client_secret"}
    // GET /api/v1/providers lists all three with the same fields.
}
#[tokio::test] async fn provider_credentials_and_formats_are_validated() {
    // bedrock or azure without format → 422 fields[0].field "format"
    // azure {format:"anthropic", api_key} → 422 "credential"
    // anthropic with no credential → 422 "credential"; with api_key and cloud_identity → 422 "credential"
    // bedrock {aws_access_key_id only} → 422 "aws_secret_access_key"; azure {azure_tenant_id only} → 422 "azure_client_id"
}
#[tokio::test] async fn provider_secrets_never_returned() {
    // After create and PATCH (AWS keys "AKIAEXAMPLE0000002"/"s3cr3t-value"/"t0ken-value", and an Azure service
    // principal with client secret "sp-s3cr3t"), no answer body contains those values, the client ID, or "api_key".
}
#[tokio::test] async fn moving_a_provider_needs_its_secret_again() {
    // PATCH plan 1's mock provider {base_url:"http://203.0.113.10/v1"} → 422 "credential"; the same with api_key → 200.
    // A bedrock provider with AWS keys: PATCH {region:"eu-west-1"} → 422 "credential".
    // A bedrock cloud-identity provider with base_url "https://proxy.example.com" → 422 "base_url".
}
#[tokio::test] async fn private_addresses_need_the_setting() {
    // POST openai_compatible base_url "http://127.0.0.1:9/v1" → 422 "base_url" with a message naming
    // allow_private_network; with allow_private_network:true → 201; base_url "http://169.254.169.254" → 422
    // "base_url" even with it.
}
#[tokio::test] async fn switching_to_cloud_identity_republishes_without_the_key() {
    // A bedrock provider with api_key "bedrock-key-123" in an environment; PATCH {cloud_identity:true}
    // → 200 {credential:"cloud_identity"}; the next published YAML lacks "bedrock-key-123".
}
```

  Plan 1's `provider_and_model` helper adds `allow_private_network: true`,
  since `http://mock:8000` doesn't resolve.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test api bedrock provider_credentials provider_secrets moving_a_provider private_addresses switching_to_cloud`
Expected: FAIL: the request bodies are refused (400, unknown fields).

- [ ] **Step 3: Implement** the body types and conversions in `api/providers.rs`. Collect every field error with plan 1's `Fields` before calling the store, so one answer lists them all.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-server`
Expected: PASS. Plan 1's provider tests are unchanged apart from the helper: `api_key` alone still creates a key provider, and `provider_key_rotation_reaches_the_gateway` still sees `base_url` as the first field error.

- [ ] **Step 5: Commit** (after the user's yes, on `main`):

```bash
git add crates/sekisho-server/src/api/providers.rs crates/sekisho-server/tests/api.rs
git commit -m "feat(server): admin API for Bedrock and Azure providers"
```

