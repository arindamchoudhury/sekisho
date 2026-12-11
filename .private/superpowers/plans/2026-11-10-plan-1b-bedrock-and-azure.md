# Plan 1b: Bedrock and Azure providers — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Admins can add Amazon Bedrock and Azure providers, with an API key,
AWS access keys, an Entra service principal or the gateway's own cloud
identity, and their models are served, governed and charged like plan 1's
providers. Every provider's base URL is checked for private and metadata
addresses.

**Architecture:** Two new provider kinds in the store, each with
kind-specific settings (Bedrock's region; Azure's endpoint URL) and a
credential that is one of four shapes. A provider now carries the API format
it serves: fixed for single-format kinds, chosen per provider for Bedrock and
Azure. The store also guards where credentials can go:
- cloud credentials only reach cloud hosts;
- moving a stored secret needs it again;
- base URLs on private or metadata addresses are refused.

The renderer turns the providers into agentgateway's `bedrock` and `azure`
providers with the right `backendAuth`. The mock model learns Bedrock's
Converse API (JSON and AWS event stream) and Azure's `v1` path, and the e2e
suite proves each testable credential shape against agentgateway v1.7.0.

**Tech Stack:** as plan 1 (Rust 1.99.1, tokio 1.54.1, axum 0.8.9, sqlx 0.9.0,
serde_json 1.0.154, testcontainers 0.28.0, jsonschema 0.60.1, reqwest 0.13.5),
plus `crc = "3.4.0"` (2025-11-26; already in `Cargo.lock` through sqlx) for
the mock's event-stream frames. PostgreSQL 18. agentgateway v1.7.0
(`26f5aeb`), still the latest release on 2026-11-10.

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`
(sections 8, 9.3 and 10; the decisions of 2026-11-10 in 9.3 and section 14).
Plan 1 (`2026-11-08-plan-1-governed-gateway-core.md`) for every interface
this plan extends. Obot's provider guide
(`docs/docs/configuration/model-providers.md` in obot-platform/obot) and its
`pkg/llmengine/providerguard.go` are the reference for the Azure endpoint
form, the rules on where keys may go, and the address check.

**Out of scope:** refusing built-in-provider models that agentgateway's
catalog can't price (plan 6); Claude Code asking for Bedrock or Foundry
deployment names rather than Anthropic's model names (plan 4's `sekisho use`
writes the environment's default models into each tool's config); Bedrock
guardrails and the Mantle endpoint preference (agentgateway's default
`runtimePreferred` stays); network egress rules that block metadata
addresses from agentgateway (plan 8); acceptance against real AWS or Azure
accounts (see "Manual check with real accounts" at the end).

## Global Constraints

- Everything in plan 1's Global Constraints still applies. In particular:
  agentgateway is used unmodified at v1.7.0 and every rendered config is
  validated against the vendored schema; hooks fail closed; PostgreSQL is the
  only stateful dependency; money is integer micro-USD.
- **A Sekisho token never reaches a provider**, for every kind and every
  credential shape. The e2e suite checks the headers the mock received.
- Provider secrets are sealed with the install's `SecretBox`, never returned
  by the API, and hidden from every `Debug` output. They are API keys, AWS
  secret access keys, session tokens and Entra client secrets. A
  cloud-identity provider stores no secret at all.
- API keys go to every provider kind as `Authorization: Bearer`, through
  `backendAuth.key` (the default location), which replaces the client's
  `Authorization`. Bedrock and Azure OpenAI API keys both accept it.
- **One provider per API format per environment** (decided). A provider's
  format is fixed when it is added: the kind's only format, or, for Bedrock
  and Azure, chosen per provider (`anthropic` or `openai`, required when
  adding one). An Azure provider on the `anthropic` route serves Claude on
  Foundry, with three conditions:
  - it needs a Foundry endpoint;
  - it needs an Entra credential (the cloud identity or a service principal),
    because Foundry takes Claude API keys only in `x-api-key`, which
    agentgateway's Azure provider can't send;
  - its models must be deployment names starting with `claude`, which is how
    agentgateway picks Foundry's `/anthropic/v1/messages`.
- Credential shapes per kind:

  | Kind | `key` | `aws_access_keys` | `azure_client_secret` | `cloud_identity` |
  |---|---|---|---|---|
  | anthropic, openai, gemini, openai_compatible | yes | no | no | no |
  | bedrock | yes (Bedrock API key) | yes | no | yes (IAM role) |
  | azure, `openai` route | yes (Azure API key) | no | yes | yes (managed or workload identity) |
  | azure, `anthropic` route | no | no | yes | yes |

- A provider's name, kind and format never change. Its credential (including
  its shape), base URL, settings and `allow_private_network` can (`PATCH`).
- **Changing where requests go needs the credential again.** An update that
  changes the base URL, a Bedrock region or an Azure endpoint must carry the
  credential in the same request when a secret is stored, so a stored secret
  is never redirected to another server (as in Obot). The stored-secret
  shapes are `key`, `aws_access_keys` and `azure_client_secret`.
- **Cloud credentials only go to cloud hosts:** the gateway's cloud identity,
  AWS access keys and Entra service principals only go to AWS or Azure hosts.
  For such a provider, a base URL must be `https://` on a host ending in
  `.amazonaws.com` or `.api.aws` (Bedrock), or in `.openai.azure.com`,
  `.services.ai.azure.com` or `.cognitiveservices.azure.com` (Azure).
  Otherwise agentgateway would send the gateway's temporary credentials (an
  AWS session token, an Entra token), or AWS signatures, wherever the URL
  points. Only a build with the `e2e` feature allows other base URLs, for the
  mock: `sekisho-server/e2e` enables a new `sekisho-store/e2e`.
- **Provider addresses** (decided; as in Obot). A base URL's host is resolved
  when the provider is saved, and every address it resolves to is checked:
  - loopback (`127.0.0.0/8`, `::1`) and private (`10.0.0.0/8`,
    `172.16.0.0/12`, `192.168.0.0/16`, `100.64.0.0/10`, `fc00::/7`)
    addresses need the provider's `allow_private_network` (off by default);
  - link-local (`169.254.0.0/16`, `fe80::/10`), unspecified and cloud metadata
    addresses (`169.254.169.254`, `fd00:ec2::254`, `100.100.100.200`,
    `168.63.129.16`) are never allowed;
  - IPv4-mapped IPv6 addresses are checked as IPv4;
  - a host that doesn't resolve from the server is refused, unless
    `allow_private_network` is on, since it may resolve only on the gateway's
    network.

  This is a save-time check: agentgateway makes the connection, so plan 8
  adds egress rules.
- New dependency versions must be at least 14 days old, indirect ones in
  `Cargo.lock` too. Any task that changes `Cargo.lock` runs
  `bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
  before its commit and applies the pins it prints.
- LF line endings. Never `git add` anything under `.private/`,
  `.superpowers/` or `CLAUDE.local.md`; check `git status --short --ignored`
  before committing.
- Work and commit directly on `main`, only after the user's yes; never push.
- **Bookkeeping after every task:** tick its steps in this file, append a line
  to `.superpowers/sdd/2026-11-10-plan-1b-bedrock-and-azure/progress.md`, keep
  this plan's status in `.private/superpowers/plans/README.md` current, add
  the commit to `CLAUDE.local.md`'s `main` history, and add an *As built* note
  here wherever the code differs from this plan.

## Review Focus

1. **Changing a provider's credential shape** (a key to the cloud identity,
   AWS keys to a key): the old secret is gone from the database and from the
   rendered config. Tests: `switching_credentials_drops_the_old_secret`
   (Task 1), `each_credential_renders_its_backend_auth` (Task 3).
2. **A cloud-identity provider with a base URL:** agentgateway skips its
   default cloud auth when `hostOverride` is set, so Sekisho must render the
   identity explicitly or the request goes out unauthenticated. Test:
   `cloud_identity_gets_explicit_auth_even_with_a_base_url` (Task 3).
3. **Settings that become hostnames:** a region such as
   `us-east-1.evil.com`, `../x`, `US-EAST-1` or one with a space, and an Azure
   endpoint such as `https://evil.com/x.openai.azure.com`,
   `https://a.b.openai.azure.com` or `http://r.openai.azure.com`, are refused,
   since agentgateway builds `bedrock-runtime.<region>.amazonaws.com` and
   `<resource>.openai.azure.com` from them. Tests: `azure_endpoints_parse` and
   `cloud_settings_are_validated` (Task 1).
4. **Bedrock model IDs with `.` and `:`** (inference profiles such as
   `us.anthropic.claude-sonnet-4-6-v1:0`) reach the right Converse path and are
   charged at the Sekisho price. Test: the e2e Bedrock tests use such an ID
   (Task 5).
5. **Secrets in logs or answers:** no secret access key, session token or
   Entra client secret appears in `Debug` output or any API answer. Tests:
   `debug_hides_cloud_secrets` (Task 1), `provider_secrets_never_returned`
   (Task 2).

---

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

- [x] **Step 1: Write the failing tests** (`providers_models.rs`; the `fields` helper returns the `FieldError` field names in order). No test may depend on DNS. Use literal addresses from the documentation range `203.0.113.0/24` for public base URLs, and set `allow_private_network: true` wherever a test is about another rule but uses a host that doesn't resolve:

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

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core && cargo test -p sekisho-store --test providers_models --test environments_keys`
Expected: FAIL to compile (`ProviderCredential`, `ProviderKind::Bedrock`, `AzureEndpoint` missing).

- [x] **Step 3: Implement**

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

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-core && cargo test -p sekisho-store && cargo test -p sekisho-store --features e2e --test providers_models an_e2e_build`
Expected: PASS, including plan 1's store tests on the migrated table.

  *As built (2026-11-10), where the code differs from this task's text:*
  - `build_snapshot` skips every Bedrock and Azure route until Task 3, not
    only non-`Key` credentials: `render.rs` can't render a Bedrock or Azure
    block without the region or endpoint, and a config the schema refuses
    stops every environment's from publishing. `render.rs` already has
    Task 3's catalog keys (`aws.bedrock`, `azure`) and the `/` path prefix;
    its provider blocks for the two kinds are placeholders no route reaches.
    Test: `bedrock_and_azure_wait_for_their_backends` (gateway
    `tests/snapshot.rs`), which Task 3 replaces.
  - The admin API already takes `allow_private_network` on create and
    `PATCH`, and plan 1's `provider_and_model` helper sets it (Task 2's
    helper change), so `sekisho-server`'s tests stay green between Tasks 1
    and 2.
  - `update_provider` validates outside the transaction (the address check
    resolves DNS), then locks the row and answers `Conflict` ("changed while
    this update was checked; try again") if it changed meanwhile.
  - A DNS lookup that takes over 5 s counts as not resolving.
  - `ProviderUpdate` derives `Default`; `CredentialKind` also has `ALL`.
    `ProviderCredential`'s `Debug` prints only the shape, such as
    `AwsAccessKeys(<hidden>)`, so `NewProvider` and `ProviderUpdate` derive
    `Debug`.
  - The migration also checks each kind's format
    (`providers_kind_format_check`) and that `options` is a JSON object, and
    drops `credential_kind`'s default after the backfill.
  - `address::host_and_port` splits a URL as the renderer's
    `Upstream::parse` does (after the last `@`, before `?` and `#`), so the
    checked host is the one agentgateway is sent to.
  - Plan 1's `provider_updates_are_validated` refused URL changes now carry
    a key, so each still tests one rule; `credentials_must_fit_the_kind` uses
    `https://rs.openai.azure.com` (a 1-character resource name fails parse
    before the Foundry rule); `cloud_credentials_only_go_to_cloud_hosts` is
    `#[cfg(not(feature = "e2e"))]`.
  - The commit also takes `Cargo.lock` (the store's new `serde` and
    `serde_json` edges; no new crates, `pin-versions.sh --lock` reports 0).

- [x] **Step 5: Commit** (after the user's yes, on `main`; done as `58e1447`):

```bash
git add Cargo.lock crates/sekisho-core/src/formats.rs crates/sekisho-store crates/sekisho-gateway crates/sekisho-server
git commit -m "feat(store): Bedrock and Azure providers, credentials and address checks"
```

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

- [x] **Step 1: Write the failing tests**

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

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test api bedrock provider_credentials provider_secrets moving_a_provider private_addresses switching_to_cloud`
Expected: FAIL: the request bodies are refused (400, unknown fields).

- [x] **Step 3: Implement** the body types and conversions in `api/providers.rs`. Collect every field error with plan 1's `Fields` before calling the store, so one answer lists them all.

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-server`
Expected: PASS. Plan 1's provider tests are unchanged apart from the helper: `api_key` alone still creates a key provider, and `provider_key_rotation_reaches_the_gateway` still sees `base_url` as the first field error.

  *As built (2026-11-10):*
  - There is no `GET /api/v1/providers/{name}` (plan 1 has none); "get"
    above is the list.
  - `switching_to_cloud_identity_republishes_without_the_key` checks the
    key is in the config before the switch and gone after, and is
    `#[ignore]`d until Task 3, since Task 1 keeps Bedrock routes out of the
    config. Run with `--ignored` today, it fails on the "before" check.
  - `PATCH` reads the provider first: its kind decides which of `region`
    and `endpoint` belongs to it when both are given (the other is a 422),
    and an unknown name is a 404 before any field check. A region or
    endpoint given replaces the stored one; the store keeps the rest.
  - `"cloud_identity": false` counts as no credential.
  - Field errors found in the request (`name`, `kind`, `format`, a
    malformed `endpoint`, a second setting, the credential's shape and its
    missing fields) come in one answer; the store's own rules (such as
    `region` required, `credential` not fitting the kind, addresses) are
    checked after them.

- [x] **Step 5: Commit** (after the user's yes, on `main`; done as `f49712b`):

```bash
git add crates/sekisho-server/src/api/providers.rs crates/sekisho-server/tests/api.rs
git commit -m "feat(server): admin API for Bedrock and Azure providers"
```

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

- [x] **Step 1: Write the failing tests** (`render.rs`; extend `fixtures::every_kind` with an environment `cloud-team` holding a Bedrock route (Anthropic format, AWS keys) and an Azure route (OpenAI format, cloud identity), and keep plan 1's `basic` golden file unchanged):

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

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-gateway`
Expected: FAIL (the new fixture routes render as plan 1's kinds, or don't compile).

- [x] **Step 3: Implement** the rules above in `render.rs` (`backend`, `default_path_prefix`, `catalog`) and `snapshot.rs`. Remove Task 1's temporary skip of non-`Key` credentials.

  *From Task 1 and 2 (2026-11-10):* Task 1's skip covers every Bedrock and
  Azure route, not only non-`Key` credentials; remove it whole, with the
  gateway test `bedrock_and_azure_wait_for_their_backends`, and replace
  `render.rs`'s placeholder Bedrock and Azure provider blocks. Remove the
  `#[ignore]` on `sekisho-server`'s
  `switching_to_cloud_identity_republishes_without_the_key` and run it in
  Step 4.

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-gateway && cargo test -p sekisho-server`
Expected: PASS; the golden file is unchanged (`git diff --exit-code crates/sekisho-gateway/tests/golden`).

  *As built (2026-11-10):*
  - Checked at agentgateway `26f5aeb` (v1.7.0): the catalog names
    `aws.bedrock` and `azure` (`crates/llm/src/{bedrock,azure}.rs`); with a
    host override `proxy/httpproxy.rs` skips the provider's default
    policies, cloud auth included; `llm/mod.rs` passes the Bedrock region
    to the signer on every request, so `{"aws": {}}` signs for the right
    region; `with_path_prefix` trims the prefix's `/`, so `/` keeps the
    absolute paths. Breaking `openAI`, `accessKeyId` or `implicit` makes
    validation fail.
  - `backend_auth` renders a cloud credential only for the kind that takes
    it (AWS keys and the cloud identity on Bedrock, Entra and the cloud
    identity on Azure). Any other pair (the store refuses them) renders an
    `unsupported` block the schema refuses, so no such config is published:
    `cloud_credentials_never_render_for_other_kinds`. A Bedrock or Azure
    route without its setting renders an empty provider block, likewise.
  - `ModelRoute`'s `Debug` shows the credential's shape
    (`CredentialKind`) and the settings.
  - `fixtures::every_kind`'s `cloud-team` sorts first, so plan 1's
    `every_kind_renders_sorted_and_valid` expects two more routes and the
    catalog keys `aws.bedrock` and `azure`, and `bare_route_skips_the_hooks`
    compares with `cloud-team-openai` (the bare route takes the first
    environment's OpenAI route).
  - Task 1's `bedrock_and_azure_wait_for_their_backends` became
    `bedrock_routes_carry_their_credential_and_format` (a Bedrock provider on
    the `openai` format with AWS keys). `sekisho-server`'s
    `switching_to_cloud_identity_republishes_without_the_key` runs again and
    passes, so the commit also takes `crates/sekisho-server/tests/api.rs`.

- [x] **Step 5: Commit** (after the user's yes, on `main`; done as `a008f75`):

```bash
git add crates/sekisho-gateway crates/sekisho-server/tests/api.rs
git commit -m "feat(gateway): render Bedrock and Azure backends"
```

### Task 4: Mock Bedrock and Azure in `sekisho-mock-model`

**Files:**
- Create: `crates/sekisho-testkit/src/eventstream.rs`
- Modify: `crates/sekisho-testkit/src/lib.rs`, `src/main.rs`, `crates/sekisho-testkit/Cargo.toml`, `Cargo.toml` (`[workspace.dependencies] crc = "3.4.0"`)

**Interfaces:**
- Consumes: plan 1's mock (request recording, `x-mock-chunks`, `x-mock-interval-ms`).
- Produces:
  - `sekisho_testkit::eventstream::frame(event_type: &str, payload: &[u8]) -> Vec<u8>`: one AWS event-stream message. The layout:
    - total length (u32 BE) and headers length (u32 BE);
    - the prelude CRC: CRC-32 (`crc::CRC_32_ISO_HDLC`) of those 8 bytes;
    - the headers `:event-type` = `event_type`, `:content-type` = `application/json` and `:message-type` = `event`, each as name length (u8), name, value type `7` (string), value length (u16 BE) and value;
    - the payload;
    - the message CRC: CRC-32 of everything before it.
  - New mock routes:
    - `POST /model/{model}/converse`: a JSON Converse answer, `{"output":{"message":{"role":"assistant","content":[{"text":"t0 t1 … "}]}},"stopReason":"end_turn","usage":{"inputTokens":1000,"outputTokens":N,"totalTokens":1000+N},"metrics":{"latencyMs":1}}`.
    - `POST /model/{model}/converse-stream`: `content-type: application/vnd.amazon.eventstream`. The frames are `messageStart` `{"role":"assistant"}`, then N `contentBlockDelta` `{"contentBlockIndex":0,"delta":{"text":"t{i} "}}` (one every `x-mock-interval-ms`), then `contentBlockStop` `{"contentBlockIndex":0}`, `messageStop` `{"stopReason":"end_turn"}` and `metadata` `{"usage":{...as above},"metrics":{"latencyMs":1}}`.
    - `POST /openai/v1/chat/completions`: the same handler as `/v1/chat/completions` (Azure's `v1` path).

    N is `x-mock-chunks` (default 20). Every request is still recorded for `/_requests`.

- [x] **Step 1: Write the failing test** (`eventstream.rs`, `#[cfg(test)]`):

```rust
#[test] fn frames_follow_the_aws_layout() {
    let f = frame("contentBlockDelta", br#"{"x":1}"#);
    // u32 BE at [0..4] == f.len(); headers length at [4..8]; CRC of [0..8] == u32 at [8..12];
    // CRC of [..len-4] == u32 at [len-4..]; the headers contain ":event-type" with value "contentBlockDelta";
    // the payload is the last 7 bytes before the message CRC.
}
```

- [x] **Step 2: Run it to see it fail**

Run: `cargo test -p sekisho-testkit eventstream`
Expected: FAIL to compile (`frame` missing).

- [x] **Step 3: Implement** `frame` and the routes. Add `crc` to the workspace and to `sekisho-testkit`.

- [x] **Step 4: Run the tests and the lockfile check**

Run: `cargo test -p sekisho-testkit && bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
Expected: PASS; "0 break the 14-day rule" (`crc` 3.4.0 was already locked).

  *As built (2026-11-11):*
  - Checked at agentgateway `26f5aeb`: `ConverseStreamOutput::deserialize`
    (`crates/llm/src/types/bedrock.rs`) reads `:message-type` and
    `:event-type` and parses each payload as the event's own JSON; the
    mock's events and the Converse answer carry every field its types
    require.
  - `frame` is built on a private `message(headers, payload)`, and a second
    test, `an_empty_message_matches_the_aws_test_vector`, checks it against
    AWS's empty-message vector (`AAAAEAAAAAAFwkjrfZjI/w==`).
  - Smoke-checked by hand against the built mock: an independent Python
    decoder verified both CRCs of all seven stream messages; a model ID
    routes with its `:` plain or as `%3A`, and `/_requests` records the
    path as sent.

- [x] **Step 5: Commit** (after the user's yes, on `main`; done as `77568a6`):

```bash
git add Cargo.toml Cargo.lock crates/sekisho-testkit
git commit -m "test(testkit): mock Bedrock Converse and Azure v1 endpoints"
```

### Task 5: Acceptance against agentgateway v1.7.0

**Files:**
- Modify: `e2e/docker-compose.yml`, `crates/sekisho-e2e/tests/e2e.rs`, `README.md`
- Bookkeeping (not in Git): this plan, the plans index, the design if anything changed, project memory, `CLAUDE.local.md`

**Interfaces:**
- Consumes: Tasks 1–4; plan 1's e2e helpers (`admin`, `ensure`, `put_env_models`, `new_key`, `wait_route`, `mock_requests`, `chat_request`, `env_budget`, `wait_spent`, `unique`).
- Produces:
  - In `e2e/docker-compose.yml`, the `agentgateway` service gains test-only AWS credentials for the cloud-identity test: `AWS_ACCESS_KEY_ID: AKIAE2EGATEWAY00001`, `AWS_SECRET_ACCESS_KEY: e2e-gateway-secret`, `AWS_REGION: us-east-1` and `AWS_EC2_METADATA_DISABLED: "true"`.
  - Every provider on the mock, including plan 1's `seed()`, sets `allow_private_network: true`, since `mock-model` resolves to Docker's private network. The Bedrock providers with AWS keys or the cloud identity point at the mock too. That is allowed only because the e2e image is built with `sekisho-server/e2e`, which enables `sekisho-store/e2e`.
  - Models used: `us.anthropic.claude-mock-v1:0` (Bedrock, Anthropic route), `gpt-oss-mock` (Bedrock, OpenAI route) and `gpt-mock-deployment` (Azure). All are priced at `"3"` / `"15"` USD per million tokens, so 1,000 input and N output tokens cost 3,000 + 15·N micro-USD.
  - Not covered end to end: Azure's cloud identity, Entra service principals and Claude on Foundry. The stack can't stand in for Azure's managed-identity endpoint or Microsoft's sign-in service, so Task 3's render tests and the manual check at the end are what prove them.

- [x] **Step 1: Write the tests** (all `#[ignore]`, each in its own fresh environment):

```rust
#[tokio::test] #[ignore] async fn bedrock_claude_code_request_is_signed_with_access_keys() {
    // Provider bedrock, format anthropic, base_url "http://mock-model:8000", region us-east-1,
    // aws_access_key_id "AKIAE2EACCESSKEY01", aws_secret_access_key "e2e-aws-secret".
    // POST /env/<env>/anthropic/v1/messages (Bearer + x-api-key = sek_ token, anthropic-version) → 200,
    // body.type == "message"; the mock saw exactly POST /model/us.anthropic.claude-mock-v1:0/converse with
    // authorization starting "AWS4-HMAC-SHA256 Credential=AKIAE2EACCESSKEY01/"; no header holds "sek_";
    // no x-api-key header.
}
#[tokio::test] #[ignore] async fn bedrock_stream_is_translated_and_charged() {
    // Same provider; stream: true, x-mock-chunks 10, interval 50 ms → SSE with "message_start",
    // 10 "content_block_delta" events and "message_stop"; an environment budget's spend becomes exactly
    // "0.00315" (wait_spent).
}
#[tokio::test] #[ignore] async fn revoking_a_key_cuts_a_bedrock_stream_under_2s() {
    // 20 chunks at 300 ms; revoke after the first delta; the stream ends within 2 s of the revoke,
    // without "message_stop".
}
#[tokio::test] #[ignore] async fn bedrock_openai_route_uses_its_api_key() {
    // Provider bedrock, format openai, api_key "e2e-bedrock-api-key"; OpenAI chat completion to
    // /env/<env>/openai → 200 chat.completion; the mock saw POST /model/gpt-oss-mock/converse with
    // authorization "Bearer e2e-bedrock-api-key" and no "sek_".
}
#[tokio::test] #[ignore] async fn bedrock_cloud_identity_signs_with_the_gateways_credentials() {
    // Provider bedrock, format anthropic, cloud_identity: true → the mock's authorization starts with
    // "AWS4-HMAC-SHA256 Credential=AKIAE2EGATEWAY00001/".
}
#[tokio::test] #[ignore] async fn azure_openai_route_uses_its_api_key_and_is_charged() {
    // Provider azure, format openai, endpoint "https://e2e-resource.openai.azure.com",
    // base_url "http://mock-model:8000", api_key "e2e-azure-key"; chat completion (1 chunk) for model
    // gpt-mock-deployment → 200; the mock saw POST /openai/v1/chat/completions, authorization
    // "Bearer e2e-azure-key", body model "gpt-mock-deployment", no "sek_"; the budget's spend becomes "0.003015".
}
```

- [x] **Step 2: Build the stack and run the new tests**

Run: `docker compose -f e2e/docker-compose.yml up -d --build --wait`, then
`cargo test -p sekisho-e2e -- --ignored --test-threads=1 --nocapture bedrock azure`
Expected: PASS. Before Tasks 1–4 these fail; now they are the gate for the whole plan.

  *From Task 3 (2026-11-10):* the e2e `bare_route` (plan 1's latency test)
  serves the first environment, by name, that has an OpenAI route. If a new
  test's environment sorts before the latency test's and is on Bedrock or
  Azure, the bare route serves that backend instead: keep the new
  environments' names after it, or check what `/bare/openai` reaches.

  RISKS, in the order to check:
  1. **Spend of `0`:** agentgateway's cost lookup may name the model differently from the request (for example, a normalised Bedrock ID). Find the lookup in `crates/agentgateway/src/llm` at v1.7.0 and render the inline catalog entry under that name.
  2. **No SigV4 header in the cloud-identity test:** agentgateway's AWS chain may not have read the environment. Check `docker compose logs agentgateway` for credential errors.
  3. **Converse-stream frames refused:** compare `frame` with the parser agentgateway uses (`aws-smithy-eventstream`) and fix the header encoding.

- [x] **Step 3: Run the whole e2e suite twice and tear down**

Run: `cargo test -p sekisho-e2e -- --ignored --test-threads=1` (twice), then `docker compose -f e2e/docker-compose.yml down -v`
Expected: all of plan 1's tests and the new ones pass both times; afterwards no `sekisho-e2e` containers or volumes remain.

- [x] **Step 4: Full verification and bookkeeping**

Run: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and the audit `bash .claude/skills/auditing-sekisho-docs/audit.sh`.
Expected: clean; all decisions present.

  Then:
  - add Bedrock and Azure to the README's status line, since the providers it lists now work;
  - set this plan to "Done" with its commits in the plans index;
  - update the project memory;
  - add the commits to `CLAUDE.local.md`.

  *As built (2026-11-11):*
  - All six new tests passed on the first run; none of the three risks
    occurred. Spend is charged at Sekisho's prices under `aws.bedrock` and
    `azure`; the mock saw `/model/us.anthropic.claude-mock-v1:0/converse`
    with the `:` as is, `Credential=AKIAE2EACCESSKEY01/<date>/us-east-1/bedrock/aws4_request`
    (and `AKIAE2EGATEWAY00001` for the cloud identity), `Bearer` keys for
    Bedrock's OpenAI route and Azure, and `/openai/v1/chat/completions`. The
    revoked Bedrock stream ended about 0.3 s after the revocation.
  - The whole suite (19 tests) passed twice: about 29 s a run; hooks added
    3.4 and 2.3 ms to the median. `down -v` left no containers, volumes or
    networks. `cargo test --workspace`: 177 passed, the 19 e2e ignored.
  - The new environments are named `via-…`, so they sort after
    `data-team`: plan 1's latency test compares `/bare/openai`, which serves
    the first environment by name with an OpenAI route, and a Bedrock or
    Azure environment there would have taken it over.
  - New helpers: `wait_route_at` (any format's route; `wait_route` is the
    OpenAI one), `cloud_env` (an environment with a $1 budget and a key),
    `messages_request` (Claude Code's headers), `the_request_since` (the one
    mock request since a point, with no `sek_` and no client credential
    header). The cloud-identity test uses its own model,
    `eu.anthropic.claude-mock-v1:0`, since model names are unique. The
    Azure test checks the deployment name through the mock's answer, which
    echoes the request's `model`, since `/_requests` records no bodies.
  - Docker Desktop was not running on 2026-11-11 and was started for the
    run.
  - The commit also takes `.claude/CLAUDE.md` (its status now says plans 1
    and 1b are built), found by the audit's reading pass; the project
    memory was brought up to date too (plan 1b's state and the wider
    decisions of 2026-11-10).

- [x] **Step 5: Commit** (after the user's yes, on `main`; done as `98daf99`):

```bash
git add e2e/docker-compose.yml crates/sekisho-e2e/tests/e2e.rs README.md .claude/CLAUDE.md
git commit -m "test(e2e): Bedrock and Azure providers against agentgateway v1.7.0"
```

## Independent review (2026-11-11)

A fresh reviewer (Opus, read-only) reviewed `a1ca31d..98daf99`: no
Critical, two Important, both fixed in `99e334b` with a test that failed
first:
- `build_snapshot` could render a new credential with the old base URL
  (separate reads), so the gateway's cloud identity could reach a non-cloud
  host for one render. `Store::provider_with_credential` now reads both from
  one row. Test: `a_credential_renders_with_the_settings_saved_with_it`
  (holds the build on a lock on `models` to land an update in between).
- A base URL with a second colon passed as host `ollama:11434`, while
  agentgateway refuses such a host override and the whole config.
  `address::host_and_port` now refuses it.

Its minors and the points it declined to judge are in the ledger
(`Final:` lines).

## Manual check with real accounts (optional, by an admin)

The e2e suite proves Sekisho's side and agentgateway's translation against
mocks. It can't prove that AWS and Azure accept the credentials, and it never
uses real ones. An admin with accounts can check that themselves, each time
with no `base_url`:
1. Add a Bedrock provider with real AWS access keys and a model with a
   Bedrock inference-profile ID they have access to. Send one Claude Code
   request through `/env/<env>/anthropic`.
2. Add an Azure provider with an API key and a deployment name. Send one
   request through `/env/<env>/openai`.
3. Add an Azure provider on the `anthropic` route with a Foundry project
   endpoint, an Entra service principal (Foundry User or Cognitive Services
   User role) and a Claude deployment. Send one Claude Code request through
   `/env/<env>/anthropic`.
4. Repeat one of them with the gateway's cloud identity, where agentgateway
   runs with an IAM role or managed identity.

Expected: answers from the real models, and spend recorded at the prices set
in Sekisho.
