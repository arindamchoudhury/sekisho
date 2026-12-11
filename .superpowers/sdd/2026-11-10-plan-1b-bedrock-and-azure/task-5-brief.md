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

- [ ] **Step 1: Write the tests** (all `#[ignore]`, each in its own fresh environment):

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

- [ ] **Step 2: Build the stack and run the new tests**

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

- [ ] **Step 3: Run the whole e2e suite twice and tear down**

Run: `cargo test -p sekisho-e2e -- --ignored --test-threads=1` (twice), then `docker compose -f e2e/docker-compose.yml down -v`
Expected: all of plan 1's tests and the new ones pass both times; afterwards no `sekisho-e2e` containers or volumes remain.

- [ ] **Step 4: Full verification and bookkeeping**

Run: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and the audit `bash .claude/skills/auditing-sekisho-docs/audit.sh`.
Expected: clean; all decisions present.

  Then:
  - add Bedrock and Azure to the README's status line, since the providers it lists now work;
  - set this plan to "Done" with its commits in the plans index;
  - update the project memory;
  - add the commits to `CLAUDE.local.md`.

- [ ] **Step 5: Commit** (after the user's yes, on `main`):

```bash
git add e2e/docker-compose.yml crates/sekisho-e2e/tests/e2e.rs README.md
git commit -m "test(e2e): Bedrock and Azure providers against agentgateway v1.7.0"
```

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
