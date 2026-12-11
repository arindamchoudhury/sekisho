### Task 1: Provider kinds, formats, settings, credentials and address checks

**Files:**
- Modify: `crates/sekisho-core/src/formats.rs`
- Create: `crates/sekisho-store/migrations/0003_bedrock_and_azure.sql`, `crates/sekisho-store/src/address.rs`
- Modify: `crates/sekisho-store/src/providers.rs`, `src/models.rs`, `src/environments.rs`, `src/lib.rs`
- Modify: `crates/sekisho-store/Cargo.toml` (feature `e2e = []`), `crates/sekisho-server/Cargo.toml` (`e2e = ["sekisho-store/e2e"]`)
- Test: `crates/sekisho-store/tests/providers_models.rs`, `tests/environments_keys.rs`. Also update the other callers of `NewProvider` and `provider_api_key` across the workspace:
  - plan 1's `provider_key_and_url_can_be_changed` (a base URL change now needs the key again);
  - every test provider on `http://mock:8000`, which now needs `allow_private_network: true` because that host doesn't resolve.

**Interfaces:**
- Consumes: plan 1's `Store`, `StoreError`, `FieldError`, `ChangeKind::Providers`, `SecretBox`.
- Produces (`sekisho_core::formats`):
  - `ApiFormat::{ALL: [ApiFormat; 3], as_str(self) -> &'static str, parse(&str) -> Option<ApiFormat>}`; `as_str` equals `path_segment` (`anthropic`, `openai`, `gemini`).
  - `ProviderKind::{Bedrock, Azure}`, wire names `bedrock` and `azure`; `ProviderKind::ALL` has 6 kinds.
  - `ProviderKind::formats(self) -> &'static [ApiFormat]`: Bedrock and Azure `[Anthropic, OpenAi]`; the others their single format. It replaces `api_format()`.
  - `AzureResourceType::{OpenAi, Foundry}`.
  - `AzureEndpoint { resource_name: String, resource_type: AzureResourceType, project_name: Option<String> }`, with `AzureEndpoint::parse(&str) -> Result<AzureEndpoint, String>` and `url(&self) -> String`.
    - Accepted forms:
      - `https://<resource>.openai.azure.com`, optionally ending in `/` or `/openai/v1[/]`, gives `OpenAi`;
      - `https://<resource>.services.ai.azure.com` gives `Foundry` without a project;
      - `https://<resource>.services.ai.azure.com/api/projects/<project>` gives `Foundry` with that project.
    - `<resource>` matches `^[A-Za-z0-9][A-Za-z0-9-]{0,62}[A-Za-z0-9]$`; `<project>` matches the same and may also contain `_`.
    - Anything else is an error that names the two accepted forms: another host, `http`, user info, a port, a query or extra path.
    - `url()` gives the canonical form, without a trailing slash.
- Produces (`sekisho_store`):
  - `ProviderCredential::{Key(String), AwsAccessKeys { access_key_id: String, secret_access_key: String, session_token: Option<String> }, AzureClientSecret { tenant_id: String, client_id: String, client_secret: String }, CloudIdentity}` with `kind(&self) -> CredentialKind`. `Debug` shows only the shape, never a key, ID, secret or token.
  - `CredentialKind::{Key, AwsAccessKeys, AzureClientSecret, CloudIdentity}` with `as_str` `key` / `aws_access_keys` / `azure_client_secret` / `cloud_identity` and `parse`.
  - `ProviderOptions::{None, Bedrock { region: String }, Azure { endpoint: AzureEndpoint }}`.
  - `NewProvider { name, kind, format: ApiFormat, base_url: Option<String>, options: ProviderOptions, credential: ProviderCredential, allow_private_network: bool }`, and `NewProvider::keyed(name: ProviderName, kind: ProviderKind, base_url: Option<String>, key: impl Into<String>) -> NewProvider` for single-format kinds (format `kind.formats()[0]`, options `None`, `allow_private_network` false).
  - `Provider { id, name, kind, format: ApiFormat, base_url, options: ProviderOptions, credential: CredentialKind, allow_private_network: bool, created_at }`.
  - `ProviderUpdate { credential: Option<ProviderCredential>, base_url: Option<Option<String>>, options: Option<ProviderOptions>, allow_private_network: Option<bool> }`.
  - `Store::provider_credential(&self, &SecretBox, Uuid) -> Result<ProviderCredential>`, replacing `provider_api_key`.
  - `address::check_destination(url: &str, allow_private: bool) -> impl Future<Output = Result<(), String>>`: the address rule in Global Constraints. It resolves with `tokio::net::lookup_host` and returns a message such as `10.1.2.3 is a private network address, which needs allow_private_network`, or `169.254.169.254 is a cloud metadata address, which can't be used`.

- [ ] **Step 1: Write the failing tests** (`providers_models.rs`; the `fields` helper returns the `FieldError` field names in order). No test may depend on DNS. Use literal addresses from the documentation range `203.0.113.0/24` for public base URLs, and set `allow_private_network: true` wherever a test is about another rule but uses a host that doesn't resolve:

```rust
#[tokio::test] async fn bedrock_and_azure_round_trip() {
    // bedrock-claude: kind Bedrock, format Anthropic, region "us-east-1",
    //   AwsAccessKeys { "AKIAEXAMPLE0000001", "aws-secret", Some("aws-session") }
    // bedrock-oss: kind Bedrock, format OpenAi, region "eu-central-1", Key("bedrock-api-key")
    // azure-gpt: kind Azure, format OpenAi, endpoint "https://my-resource.openai.azure.com", CloudIdentity
    // azure-claude: kind Azure, format Anthropic, endpoint "https://my-foundry.services.ai.azure.com/api/projects/team",
    //   AzureClientSecret { "11111111-2222-3333-4444-555555555555", "66666666-7777-8888-9999-000000000000", "sp-secret" }
    // list_providers() returns all four with their format, options and CredentialKind;
    // provider_credential() returns each credential exactly; `select credential_ciphertext` is NULL only for azure-gpt.
}
#[tokio::test] async fn credentials_must_fit_the_kind() {
    // Anthropic + AwsAccessKeys → ["credential"]; Azure + AwsAccessKeys → ["credential"];
    // Bedrock + AzureClientSecret → ["credential"]; OpenAi + CloudIdentity → ["credential"];
    // Azure Anthropic + Key → ["credential"]; Azure Anthropic + endpoint "https://r.openai.azure.com" → ["endpoint"];
    // Bedrock + format Gemini → ["format"]; OpenAi + format Anthropic → ["format"].
}
#[tokio::test] async fn cloud_settings_are_validated() {
    // Bedrock without region → ["region"]; region "US-EAST-1", "us-east-1.evil.com", "../x",
    //   "us east 1" → ["region"]; "us-gov-west-1", "ap-southeast-3" are accepted.
    // Azure without an endpoint, or with one AzureEndpoint::parse refuses → ["endpoint"].
    // Anthropic with Bedrock options → ["region"] (settings belong to their kind).
    // AwsAccessKeys: access_key_id "akia lower" → ["aws_access_key_id"]; empty secret → ["aws_secret_access_key"];
    //   Some("") session token → ["aws_session_token"].
    // AzureClientSecret: tenant_id "not a tenant!" → ["azure_tenant_id"] (a GUID or a domain such as
    //   "contoso.onmicrosoft.com" is accepted); client_id "nope" → ["azure_client_id"] (a GUID);
    //   empty secret → ["azure_client_secret"].
}
#[tokio::test] async fn switching_credentials_drops_the_old_secret() {
    // bedrock with AwsAccessKeys; update credential to CloudIdentity → stored ciphertext NULL,
    // credential_kind cloud_identity, notifies Providers; then to Key("k2") → provider_credential = Key("k2").
    // A refused update (Azure → AwsAccessKeys) changes nothing.
}
#[tokio::test] async fn cloud_credentials_only_go_to_cloud_hosts() {
    // (Runs without the e2e feature. Each provider sets allow_private_network: true, so only the cloud-host
    // rule decides.)
    // Bedrock CloudIdentity with base_url "https://proxy.example.com" → ["base_url"]; AwsAccessKeys the same;
    // "https://vpce-0a1b-x.bedrock-runtime.us-east-1.vpce.amazonaws.com" is accepted for both;
    // Azure CloudIdentity or AzureClientSecret with "https://proxy.example.com" → ["base_url"];
    // Bedrock Key (API key) with a public base URL "http://203.0.113.10:8000" is accepted, as for every keyed provider.
}
#[cfg(feature = "e2e")]
#[tokio::test] async fn an_e2e_build_lets_cloud_credentials_reach_a_mock() {
    // Bedrock CloudIdentity and AwsAccessKeys with base_url "http://mock-model:8000"
    // and allow_private_network: true are accepted.
}
#[tokio::test] async fn moving_a_stored_secret_needs_it_again() {
    // Key provider: update base_url alone → ["credential"]; base_url plus a credential → ok.
    // Bedrock AwsAccessKeys: update region alone → ["credential"]. Azure AzureClientSecret:
    // update endpoint alone → ["credential"]. Bedrock CloudIdentity: update region alone → ok.
    // A credential-only update (rotation) needs nothing else.
}
#[tokio::test] async fn provider_addresses_are_checked() {
    // Without allow_private_network: base_url "http://127.0.0.1:8000", "http://10.1.2.3",
    //   "http://[::1]:8000", "http://no-such-host.invalid" → ["base_url"]; "http://203.0.113.10" is accepted.
    // With it: the first four are accepted.
    // Never, even with it: "http://169.254.169.254/", "http://[fd00:ec2::254]", "http://0.0.0.0",
    //   "http://[::ffff:169.254.169.254]", "http://100.100.100.200" → ["base_url"].
    // Updating allow_private_network to false on a provider whose base URL is private → ["base_url"].
}
#[tokio::test] async fn claude_on_azure_needs_claude_deployments() {
    // Model "gpt-x" on azure-claude → ["name"]; "claude-sonnet-x" and "Claude-Opus" are accepted;
    // "gpt-x" on azure-gpt is accepted.
}
#[test] fn debug_hides_cloud_secrets() {
    // format!("{:?}") of NewProvider, ProviderCredential and ProviderUpdate holding AwsAccessKeys
    // { .., secret_access_key: "s3cr3t-value", session_token: Some("t0ken-value") } or AzureClientSecret
    // { .., client_secret: "sp-s3cr3t" } contains none of those values.
}
```

  More tests:
  - In `formats.rs`'s unit tests, add `azure_endpoints_parse`. It covers each
    accepted form, with and without a trailing slash, and the refusals:
    `http://r.openai.azure.com`, `https://evil.com/x.openai.azure.com`,
    `https://a.b.openai.azure.com`, `https://u@r.openai.azure.com`,
    `https://r.openai.azure.com:8443`, `https://r.openai.azure.com/?x=1` and
    `https://r.cognitiveservices.azure.com`. The error for the last one names
    the OpenAI endpoint form.
  - In `environments_keys.rs`, add `bedrock_formats_count_per_provider`: an
    environment with models from `bedrock-claude` (Anthropic) and
    `bedrock-oss` (OpenAi) saves; adding a model of an `openai` provider to it
    is refused with `["models"]` (two providers for the OpenAI format).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core && cargo test -p sekisho-store --test providers_models --test environments_keys`
Expected: FAIL to compile (`ProviderCredential`, `ProviderKind::Bedrock`, `AzureEndpoint` missing).

- [ ] **Step 3: Implement**

  - Migration `0003_bedrock_and_azure.sql`, which upgrades plan 1's table in place:
    - replace the inline kind check (PostgreSQL named it `providers_kind_check`; confirm with `\d providers`) with one that adds `bedrock` and `azure`;
    - add `api_format text`, backfilled from `kind` (`anthropic`, `gemini`, else `openai`), then `NOT NULL` with a check for the three formats;
    - add `options jsonb NOT NULL DEFAULT '{}'` and `allow_private_network boolean NOT NULL DEFAULT false`;
    - rename `api_key_ciphertext` to `credential_ciphertext` and drop its `NOT NULL`;
    - add `credential_kind text NOT NULL DEFAULT 'key'`, checked to the four kinds, and the check `(credential_kind = 'cloud_identity') = (credential_ciphertext IS NULL)`.
  - Storage:
    - `Key` seals the key bytes, as plan 1 did, so existing rows stay valid.
    - `AwsAccessKeys` and `AzureClientSecret` seal their fields as JSON.
    - `CloudIdentity` stores `NULL`.
    - `options` holds `{"region": ...}`, `{"endpoint": <AzureEndpoint::url()>}` or `{}`, read back according to `kind`.
  - Validation, as `FieldError`s with these field names:
    - `format`: the format must be in `kind.formats()`;
    - `credential`: the shape must fit the table in Global Constraints;
    - `region`: `^[a-z]{2}(-[a-z]+)+-[0-9]{1,2}$`, required for Bedrock and refused elsewhere;
    - `endpoint`: required for Azure, must pass `AzureEndpoint::parse`, and must be Foundry on the `anthropic` route;
    - `aws_access_key_id`: `^[A-Z0-9]{16,128}$`;
    - `aws_secret_access_key`, `azure_client_secret` and `api_key`: non-empty;
    - `aws_session_token`: non-empty when given;
    - `azure_tenant_id`: a GUID, or a domain of letters, digits, dots and hyphens;
    - `azure_client_id`: a GUID;
    - `base_url`: plan 1's rules; still required for `openai_compatible` and optional otherwise. With a cloud credential it must also be on the cloud hosts in Global Constraints, unless `cfg!(feature = "e2e")`. It is then checked with `check_destination`, which is async and so runs before the transaction.
  - `update_provider` validates the merged result exactly as `create_provider` does.
    - If the merged base URL or settings differ from the stored ones while a secret is stored, the update must carry a `credential`. Otherwise it fails on `credential` with "changing where requests go needs the credential again".
    - Report that error after any `base_url` errors.
  - `create_model`: on an Azure provider with the `anthropic` format, the name must start with `claude`, ignoring case (agentgateway's `is_anthropic_model`). Otherwise it fails on `name`.
  - Environments read the format from `providers.api_format`.
  - The snapshot reads credentials through `provider_credential`; the full rendering change comes in Task 3. For this task, treat a non-`Key` credential as unsupported in `build_snapshot`: skip the route with a warning.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-core && cargo test -p sekisho-store && cargo test -p sekisho-store --features e2e --test providers_models an_e2e_build`
Expected: PASS, including plan 1's store tests on the migrated table.

- [ ] **Step 5: Commit** (after the user's yes, on `main`):

```bash
git add crates/sekisho-core/src/formats.rs crates/sekisho-store crates/sekisho-gateway crates/sekisho-server
git commit -m "feat(store): Bedrock and Azure providers, credentials and address checks"
```

