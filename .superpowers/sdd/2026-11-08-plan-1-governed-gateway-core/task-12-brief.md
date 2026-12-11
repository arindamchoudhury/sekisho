### Task 12: End-to-end acceptance against agentgateway v1.7.0

**Files:**
- Create: `crates/sekisho-testkit/{Cargo.toml,src/main.rs}`, `Dockerfile`, `e2e/docker-compose.yml`, `crates/sekisho-e2e/{Cargo.toml,tests/e2e.rs}`

**Interfaces:**
- Consumes: everything above.
- Produces:
  - `sekisho-mock-model`: an OpenAI-compatible `POST /v1/chat/completions`.
    - It streams one chunk per second (`x-mock-chunks`, default 20) and ends with usage (`prompt_tokens: 1000`, `completion_tokens: <chunks>`).
    - It answers non-streaming requests with the same usage.
    - `TCP_NODELAY` is on, avoiding the spike's 40 ms artefact.
    - `GET /_last_headers` returns the headers of the last model request it received, for the credential-leak test.
  - `Dockerfile`: a multi-stage build producing `sekisho` and `sekisho-mock-model`.
  - `e2e/docker-compose.yml` services:
    - `postgres:18`;
    - `sekisho serve`, with hook targets `sekisho:9080` and `sekisho:9081`;
    - `gateway-agent`, sharing volume `agwcfg` with agentgateway;
    - `cr.agentgateway.dev/agentgateway:v1.7.0`, run with `-f /config/config.yaml`, `SESSION_KEY` set and port 3000 published;
    - `mock-model`.
  - The tests seed data through the admin API: provider `mock` (`OpenAiCompatible`, `base_url: mock-model:8000`), model `mock-model` priced 3 and 15 USD per 1M tokens, environment `data-team`.

- [ ] **Step 1: Write the failing tests** (`#[ignore]`; run with the stack up):

```rust
#[tokio::test] #[ignore] async fn new_environment_live_under_5s() { /* PUT ml-team; poll POST /env/ml-team/openai/... until 200; assert elapsed < 5 s */ }
#[tokio::test] #[ignore] async fn revoke_cuts_running_stream_under_2s() { /* start 15-chunk stream; after 3 chunks revoke; assert no chunk arrives > 2 s after revoke and stream ends without [DONE]; next request → 403 reason revoked */ }
#[tokio::test] #[ignore] async fn budget_refuses_next_request_with_message() { /* env budget $0.01; 100-chunk requests cost $0.0045 each; 4th request → 429 budget_exhausted with message */ }
#[tokio::test] #[ignore] async fn spend_equals_catalog_price() { /* one request (1000 in, 100 out) → budget status spent == 4500 micro-USD */ }
#[tokio::test] #[ignore] async fn hooks_add_under_5ms_median() { /* 40 requests each to /bare/openai (SEKISHO_E2E_BARE_ROUTE=1) and /env/data-team/openai; median difference < 5 ms */ }
#[tokio::test] #[ignore] async fn sekisho_token_never_reaches_provider() {
    // send with both `Authorization: Bearer <sek_ token>` and `x-api-key: <sek_ token>`, as Claude Code does
    let h = mock_last_headers().await;
    assert!(h.values().all(|v| !v.contains("sek_")), "{h:?}");
    assert!(h.values().any(|v| v.contains(MOCK_PROVIDER_KEY)));
}
#[tokio::test] #[ignore] async fn unrelated_config_change_keeps_stream() { /* stream on data-team while PUT ml-team twice → all chunks + [DONE] */ }
#[tokio::test] #[ignore] async fn sekisho_down_requests_refused() { /* docker compose stop sekisho; request → status != 200 (agentgateway fails closed); start sekisho again */ }
```

- [ ] **Step 2: Run:**

```bash
docker compose -f e2e/docker-compose.yml up -d --build
```
```bash
cargo test -p sekisho-e2e -- --ignored --test-threads=1
```

Expected: FAIL on the first missing piece.
- [ ] **Step 3: Implement** the testkit, Dockerfile, Compose file and the bare-route test switch (render only, behind `SEKISHO_E2E_BARE_ROUTE`).
- [ ] **Step 4: Run** both commands again — Expected: all eight PASS. Then run `docker compose -f e2e/docker-compose.yml down -v`.
- [ ] **Step 5: Commit** `crates/sekisho-testkit crates/sekisho-e2e Dockerfile e2e` — `test(e2e): acceptance against agentgateway v1.7.0`.
