//! The acceptance tests of plans 1, 1b and 1c, against the stack in
//! `e2e/docker-compose.yml`. Ignored by default; run with the stack up:
//!   cargo test -p sekisho-e2e -- --ignored --test-threads=1

use std::time::Duration;

use reqwest::StatusCode;
use sekisho_e2e::*;
use sekisho_hooks::ratelimit::TALLY_WAIT;
use sekisho_hooks::tokens::count_text;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

#[tokio::test]
#[ignore]
async fn new_environment_live_under_5s() {
    seed().await;
    let env = unique("ml-team");
    let started = Instant::now();
    put_env(&env).await;
    let (_, token) = new_key(&env).await;
    loop {
        let (status, _) = chat(&env, &token, 1).await;
        if status == StatusCode::OK {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{env} not live within 5 s (last {status})"
        );
        sleep(Duration::from_millis(50)).await;
    }
    println!("{env} live after {:?}", started.elapsed());
}

#[tokio::test]
#[ignore]
async fn revoke_cuts_running_stream_under_2s() {
    let (env, id, token) = fresh_env("revoke").await;
    let mut resp = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        MODEL,
        15,
        1000,
        true,
    )
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut text = String::new();
    let mut revoked_at = None;
    let mut last_chunk_at = Instant::now();
    // The stream ends cleanly or with an error once it is cut; both end the loop.
    while let Ok(Some(bytes)) = resp.chunk().await {
        last_chunk_at = Instant::now();
        if let Some(at) = revoked_at {
            assert!(
                last_chunk_at.duration_since(at) <= Duration::from_secs(2),
                "a chunk arrived {:?} after revocation",
                last_chunk_at.duration_since(at)
            );
        }
        text.push_str(&String::from_utf8_lossy(&bytes));
        if revoked_at.is_none() && text.matches("\"content\"").count() >= 3 {
            let (s, _) = admin("POST", &format!("/api/v1/keys/{id}/revoke"), None).await;
            assert_eq!(s, StatusCode::NO_CONTENT);
            revoked_at = Some(Instant::now());
        }
    }
    let revoked_at = revoked_at.expect("three chunks before the revocation");
    let ended = last_chunk_at.max(Instant::now()).duration_since(revoked_at);
    println!(
        "stream ended {ended:?} after revocation; {} content chunks",
        text.matches("\"content\"").count()
    );
    assert!(
        ended <= Duration::from_secs(2) + Duration::from_millis(500),
        "stream ran {ended:?} past revocation"
    );
    assert!(!text.contains("[DONE]"), "the stream was not cut");
    let (status, body) = chat(&env, &token, 1).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["reason"], "revoked", "{body}");
}

#[tokio::test]
#[ignore]
async fn budget_refuses_next_request_with_message() {
    seed().await;
    let env = unique("budget-team");
    put_env(&env).await;
    // The budget comes first, so the free probe below is the only other request.
    let budget = env_budget(&env, "0.01").await;
    let (_, token) = new_key(&env).await;
    wait_route(&env, &token).await;
    // 100-chunk requests cost $0.0045 each (1000 in at $3/M, 100 out at $15/M).
    for (n, total) in [(1, "0.0045"), (2, "0.009"), (3, "0.0135")] {
        let (status, body) = chat(&env, &token, 100).await;
        assert_eq!(status, StatusCode::OK, "request {n}: {body}");
        wait_spent(&budget, total).await;
    }
    // D234: 402 with `x-should-retry: false`, through agentgateway.
    let resp = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        MODEL,
        100,
        0,
        false,
    )
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), StatusCode::PAYMENT_REQUIRED);
    assert_eq!(
        resp.headers()
            .get("x-should-retry")
            .and_then(|v| v.to_str().ok()),
        Some("false")
    );
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error"], "budget_exhausted");
    let message = body["message"].as_str().unwrap();
    assert!(
        message.starts_with("Budget '") && message.contains("is used up until"),
        "{message}"
    );
}

#[tokio::test]
#[ignore]
async fn spend_equals_catalog_price() {
    seed().await;
    let env = unique("spend-team");
    put_env(&env).await;
    let budget = env_budget(&env, "1").await;
    let (_, token) = new_key(&env).await;
    wait_route(&env, &token).await;
    let (status, body) = chat(&env, &token, 100).await; // 1000 in, 100 out
    assert_eq!(status, StatusCode::OK, "{body}");
    wait_spent(&budget, "0.0045").await; // 4500 micro-USD
}

#[tokio::test]
#[ignore]
async fn hooks_add_under_5ms_median() {
    seed().await;
    let (_, token) = new_key("data-team").await;
    wait_route("data-team", &token).await;
    let client = http();
    let time = async |path: &str, token: Option<&str>| {
        let started = Instant::now();
        let resp = chat_request(&client, path, token, MODEL, 1, 0, false)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        resp.bytes().await.unwrap();
        started.elapsed()
    };
    for _ in 0..5 {
        time("/bare/openai", None).await; // warm up connections
        time("/env/data-team/openai", Some(&token)).await;
    }
    let (mut bare, mut hooked) = (Vec::new(), Vec::new());
    for _ in 0..40 {
        bare.push(time("/bare/openai", None).await);
        hooked.push(time("/env/data-team/openai", Some(&token)).await);
    }
    let (bare, hooked) = (median(bare), median(hooked));
    println!("median without hooks {bare:?}, with hooks {hooked:?}");
    assert!(
        hooked.saturating_sub(bare) < Duration::from_millis(5),
        "hooks add {:?}",
        hooked.saturating_sub(bare)
    );
}

#[tokio::test]
#[ignore]
async fn sekisho_token_never_reaches_provider() {
    seed().await;
    let (_, token) = new_key("data-team").await;
    wait_route("data-team", &token).await;
    // send with both `Authorization: Bearer <sek_ token>` and `x-api-key: <sek_ token>`, as Claude Code does
    let resp = chat_request(
        &http(),
        "/env/data-team/openai",
        Some(&token),
        MODEL,
        1,
        0,
        false,
    )
    .header("x-api-key", &token)
    .header("api-key", &token)
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let h: serde_json::Map<String, Value> = http()
        .get(format!("{MOCK}/_last_headers"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        h.values().all(|v| !v.as_str().unwrap().contains("sek_")),
        "{h:?}"
    );
    assert!(
        h.values()
            .any(|v| v.as_str().unwrap().contains(MOCK_PROVIDER_KEY)),
        "{h:?}"
    );
}

#[tokio::test]
#[ignore]
async fn unrelated_config_change_keeps_stream() {
    seed().await;
    let (_, token) = new_key("data-team").await;
    wait_route("data-team", &token).await;
    let mut resp = chat_request(
        &http(),
        "/env/data-team/openai",
        Some(&token),
        MODEL,
        10,
        300,
        true,
    )
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut text = String::new();
    let mut changed = false;
    while let Some(bytes) = resp.chunk().await.unwrap() {
        text.push_str(&String::from_utf8_lossy(&bytes));
        if !changed && text.contains("\"content\"") {
            // Two new config versions while the stream runs.
            put_env(&unique("ml-team")).await;
            put_env(&unique("ml-team")).await;
            changed = true;
        }
    }
    assert!(changed);
    assert_eq!(text.matches("\"content\"").count(), 10, "{text}");
    assert!(text.contains("[DONE]"));
}

/// Changing the environment a stream belongs to (here: allowing a second
/// model) re-renders that stream's own route. The change goes live while the
/// stream runs, and the stream still finishes.
#[tokio::test]
#[ignore]
async fn a_change_to_the_streams_own_environment_keeps_it() {
    let (env, _, token) = fresh_env("own-change").await;
    ensure(
        "/api/v1/models",
        json!({ "name": MODEL_B, "provider": "mock", "input_price": "3", "output_price": "15" }),
    )
    .await;
    let route = format!("/env/{env}/openai");
    let mut resp = chat_request(&http(), &route, Some(&token), MODEL, 10, 300, true)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut text = String::new();
    let mut changed = false;
    while let Some(bytes) = resp.chunk().await.unwrap() {
        text.push_str(&String::from_utf8_lossy(&bytes));
        if !changed && text.contains("\"content\"") {
            put_env_models(&env, &[MODEL, MODEL_B]).await;
            let start = Instant::now();
            loop {
                let status = chat_request(&http(), &route, Some(&token), MODEL_B, 1, 0, false)
                    .send()
                    .await
                    .unwrap()
                    .status();
                if status == StatusCode::OK {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(2),
                    "{env}'s change not live within 2 s (last {status})"
                );
                sleep(Duration::from_millis(50)).await;
            }
            changed = true;
        }
    }
    assert!(changed);
    assert_eq!(text.matches("\"content\"").count(), 10, "{text}");
    assert!(text.contains("[DONE]"));
}

#[tokio::test]
#[ignore]
async fn sekisho_down_requests_refused() {
    seed().await;
    let (_, token) = new_key("data-team").await;
    wait_route("data-team", &token).await;
    compose(&["stop", "sekisho"]);
    let (status, body) = chat("data-team", &token, 1).await;
    compose(&["start", "sekisho"]);
    assert_ne!(
        status,
        StatusCode::OK,
        "agentgateway served a request without its hooks: {body}"
    );
    // Leave the stack ready: wait until requests pass again.
    let start = Instant::now();
    while chat("data-team", &token, 1).await.0 != StatusCode::OK {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "sekisho did not come back"
        );
        sleep(Duration::from_millis(250)).await;
    }
}

/// A model the environment doesn't list is refused before the provider.
#[tokio::test]
#[ignore]
async fn unlisted_model_never_reaches_the_provider() {
    let (env, _, token) = fresh_env("listed").await;
    let before = mock_requests().await.len();
    let resp = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        "gpt-not-listed",
        1,
        0,
        false,
    )
    .send()
    .await
    .unwrap();
    // Sekisho's extAuthz answers before agentgateway's model router.
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error"], "model_not_found", "{body}");
    assert_eq!(
        body["message"],
        "this environment has no model named gpt-not-listed"
    );
    assert_eq!(
        mock_requests().await.len(),
        before,
        "the provider was called"
    );
}

/// Whatever path or method a client uses under a model route, the provider
/// sees only a POST to its model endpoint: a key can't reach the provider's
/// other endpoints (files, stored completions, fine-tuning) with its key.
#[tokio::test]
#[ignore]
async fn only_model_calls_reach_the_provider() {
    let (env, _, token) = fresh_env("paths").await;
    let before = mock_requests().await.len();
    for (method, path) in [
        ("GET", "/v1/models"),
        ("GET", "/v1/files"),
        ("POST", "/v1/files"),
        ("DELETE", "/v1/files/file-abc"),
        ("GET", "/v1/chat/completions"),
        ("POST", "/v1/fine_tuning/jobs"),
    ] {
        let status = raw_status(
            method,
            &format!("/env/{env}/openai{path}"),
            &token,
            &chat_body(MODEL),
        )
        .await;
        // Sekisho's extAuthz: not a POST to a model endpoint.
        assert_eq!(status, 404, "{method} {path}");
    }
    for r in &mock_requests().await[before..] {
        assert_eq!(
            (r["method"].as_str(), r["path"].as_str()),
            (Some("POST"), Some("/v1/chat/completions")),
            "{r}"
        );
    }
}

/// A key for one environment never gets another environment's models, however
/// the path is encoded. agentgateway v1.8.1 matches routes on the raw path;
/// Sekisho takes the environment from the matched route, never the path.
#[tokio::test]
#[ignore]
async fn encoded_paths_cannot_cross_environments() {
    let (a, _, token_a) = fresh_env("cross-a").await;
    ensure(
        "/api/v1/models",
        json!({ "name": MODEL_B, "provider": "mock", "input_price": "3", "output_price": "15" }),
    )
    .await;
    let b = unique("cross-b");
    put_env_models(&b, &[MODEL_B]).await;
    let (_, token_b) = new_key(&b).await;
    wait_route(&b, &token_b).await;
    let body = chat_body(MODEL_B);
    assert_eq!(
        raw_status(
            "POST",
            &format!("/env/{b}/openai/v1/chat/completions"),
            &token_b,
            &body
        )
        .await,
        200,
        "b's own key works"
    );
    // b's route: a's key is for another environment.
    let path = format!("/env/{b}/openai/v1/chat/completions");
    assert_eq!(raw_status("POST", &path, &token_a, &body).await, 403);
    // a's route (the environment is the path's first segment), but no model
    // endpoint: Sekisho's 404.
    for path in [
        format!("/env/{a}/openai/%2e%2e/%2e%2e/{b}/openai/v1/chat/completions"),
        format!("/env/{a}/openai/%2E%2E/%2E%2E/{b}/openai/v1/chat/completions"),
        format!("/env/{a}/openai/..%2f..%2f{b}/openai/v1/chat/completions"),
        format!("/env/{a}/openai/../../{b}/openai/v1/chat/completions"),
        format!("/env/{a}/openai//../../{b}/openai/v1/chat/completions"),
    ] {
        let status = raw_status("POST", &path, &token_a, &body).await;
        assert_eq!(status, 404, "{path}");
    }
}

/// Built-in provider kinds (here Anthropic and OpenAI, pointed at the mock
/// by a base URL without a path) get only their own key, never a client
/// credential, and only on their model endpoint. Anthropic-format requests
/// stay in Anthropic format.
#[tokio::test]
#[ignore]
async fn built_in_providers_get_their_key_on_their_model_endpoint() {
    seed().await;
    for (name, kind, key) in [
        ("mock-anthropic", "anthropic", ANTHROPIC_KEY),
        ("mock-openai", "openai", OPENAI_KEY),
    ] {
        ensure(
            "/api/v1/providers",
            json!({
                "name": name, "kind": kind, "base_url": "http://mock-model:8000", "api_key": key,
                "allow_private_network": true
            }),
        )
        .await;
    }
    for (model, provider) in [(CLAUDE_MODEL, "mock-anthropic"), (GPT_MODEL, "mock-openai")] {
        ensure(
            "/api/v1/models",
            json!({ "name": model, "provider": provider, "input_price": "3", "output_price": "15" }),
        )
        .await;
    }
    let env = unique("builtin");
    put_env_models(&env, &[CLAUDE_MODEL, GPT_MODEL]).await;
    let (_, token) = new_key(&env).await;
    wait_route(&env, &token).await;
    let before = mock_requests().await.len();

    // Claude Code sends its token as both Authorization and x-api-key.
    let messages = json!({ "model": CLAUDE_MODEL, "max_tokens": 16, "messages": [{ "role": "user", "content": "hi" }] });
    let resp = http()
        .post(format!("{GATEWAY}/env/{env}/anthropic/v1/messages"))
        .bearer_auth(&token)
        .header("x-api-key", &token)
        .header("anthropic-version", "2023-06-01")
        .header("x-mock-chunks", "1")
        .json(&messages)
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["type"], "message",
        "not an Anthropic answer: {answer}"
    );

    let resp = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        GPT_MODEL,
        1,
        0,
        false,
    )
    .header("x-api-key", &token)
    .header("api-key", &token)
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // Other paths under the routes still go only to the model endpoints.
    for (route, body) in [("anthropic", &messages), ("openai", &chat_body(GPT_MODEL))] {
        let status = raw_status(
            "POST",
            &format!("/env/{env}/{route}/v1/files"),
            &token,
            body,
        )
        .await;
        println!("POST /{route}/v1/files -> {status}");
    }

    for r in &mock_requests().await[before..] {
        let headers = r["headers"].as_object().unwrap();
        assert!(
            headers
                .values()
                .all(|v| !v.as_str().unwrap().contains("sek_")),
            "{r}"
        );
        match (r["method"].as_str(), r["path"].as_str()) {
            (Some("POST"), Some("/v1/messages")) => {
                assert_eq!(headers.get("x-api-key"), Some(&json!(ANTHROPIC_KEY)), "{r}");
                assert_eq!(headers.get("authorization"), None, "{r}");
            }
            (Some("POST"), Some("/v1/chat/completions")) => {
                assert_eq!(
                    headers.get("authorization"),
                    Some(&json!(format!("Bearer {OPENAI_KEY}"))),
                    "{r}"
                );
                assert_eq!(headers.get("x-api-key"), None, "{r}");
            }
            _ => panic!("reached the provider: {r}"),
        }
    }
}

// Bedrock and Azure (plan 1b). Their providers point at the mock model; the
// e2e image is built with sekisho-server/e2e, which is the only build that
// lets cloud credentials go to a host other than AWS's or Azure's. The mock
// is on Docker's private network, hence allow_private_network.

/// Bedrock on the Anthropic route with AWS access keys.
const BEDROCK_CLAUDE: &str = "us.anthropic.claude-mock-v1:0";
const E2E_ACCESS_KEY: &str = "AKIAE2EACCESSKEY01";
/// Bedrock on the Anthropic route with the gateway's own AWS credentials
/// (set on the agentgateway service in e2e/docker-compose.yml).
const BEDROCK_CLOUD_CLAUDE: &str = "eu.anthropic.claude-mock-v1:0";
const GATEWAY_ACCESS_KEY: &str = "AKIAE2EGATEWAY00001";
/// Bedrock on the OpenAI route with a Bedrock API key.
const BEDROCK_OSS: &str = "gpt-oss-mock";
const BEDROCK_API_KEY: &str = "e2e-bedrock-api-key";
/// Azure OpenAI with an API key.
const AZURE_DEPLOYMENT: &str = "gpt-mock-deployment";
const AZURE_KEY: &str = "e2e-azure-key";

/// Creates a provider on the mock and its model (3 / 15 USD per million
/// tokens) unless an earlier run did.
async fn ensure_cloud_provider(provider: Value, model: &str) {
    let mut provider = provider;
    provider["base_url"] = json!("http://mock-model:8000");
    provider["allow_private_network"] = json!(true);
    let name = provider["name"].clone();
    ensure("/api/v1/providers", provider).await;
    ensure(
        "/api/v1/models",
        json!({ "name": model, "provider": name, "input_price": "3", "output_price": "15" }),
    )
    .await;
}

async fn ensure_bedrock_keys() {
    ensure_cloud_provider(
        json!({
            "name": "bedrock-keys", "kind": "bedrock", "region": "us-east-1",
            "aws_access_key_id": E2E_ACCESS_KEY, "aws_secret_access_key": "e2e-aws-secret"
        }),
        BEDROCK_CLAUDE,
    )
    .await;
}

#[tokio::test]
#[ignore]
async fn bedrock_claude_code_request_is_signed_with_access_keys() {
    ensure_bedrock_keys().await;
    let (env, _, token, _) = cloud_env("bedrock-keys", &[BEDROCK_CLAUDE], "anthropic").await;
    let before = mock_requests().await.len();
    let resp = messages_request(&env, &token, BEDROCK_CLAUDE, 1, 0, false)
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["type"], "message",
        "not an Anthropic answer: {answer}"
    );

    let r = the_request_since(before).await;
    assert_eq!(r["method"], "POST", "{r}");
    assert_eq!(
        r["path"],
        format!("/model/{BEDROCK_CLAUDE}/converse"),
        "{r}"
    );
    let signature = header(&r, "authorization");
    assert!(
        signature.starts_with(&format!("AWS4-HMAC-SHA256 Credential={E2E_ACCESS_KEY}/"))
            && signature.contains("/us-east-1/bedrock/aws4_request"),
        "{r}"
    );
}

#[tokio::test]
#[ignore]
async fn bedrock_stream_is_translated_and_charged() {
    ensure_bedrock_keys().await;
    let (env, _, token, budget) = cloud_env("bedrock-stream", &[BEDROCK_CLAUDE], "anthropic").await;
    let resp = messages_request(&env, &token, BEDROCK_CLAUDE, 10, 50, true)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let text = resp.text().await.unwrap();
    assert!(text.contains("event: message_start"), "{text}");
    assert_eq!(
        text.matches("event: content_block_delta").count(),
        10,
        "{text}"
    );
    assert!(text.contains("event: message_stop"), "{text}");
    // 1000 input tokens at $3/M and 10 output at $15/M, at Sekisho's price.
    wait_spent(&budget, "0.00315").await;
}

#[tokio::test]
#[ignore]
async fn revoking_a_key_cuts_a_bedrock_stream_under_2s() {
    ensure_bedrock_keys().await;
    let (env, id, token, _) = cloud_env("bedrock-revoke", &[BEDROCK_CLAUDE], "anthropic").await;
    let mut resp = messages_request(&env, &token, BEDROCK_CLAUDE, 20, 300, true)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut text = String::new();
    let mut revoked_at = None;
    let mut last_chunk_at = Instant::now();
    // The stream ends cleanly or with an error once it is cut; both end the loop.
    while let Ok(Some(bytes)) = resp.chunk().await {
        last_chunk_at = Instant::now();
        if let Some(at) = revoked_at {
            assert!(
                last_chunk_at.duration_since(at) <= Duration::from_secs(2),
                "a chunk arrived {:?} after revocation",
                last_chunk_at.duration_since(at)
            );
        }
        text.push_str(&String::from_utf8_lossy(&bytes));
        if revoked_at.is_none() && text.contains("event: content_block_delta") {
            let (s, _) = admin("POST", &format!("/api/v1/keys/{id}/revoke"), None).await;
            assert_eq!(s, StatusCode::NO_CONTENT);
            revoked_at = Some(Instant::now());
        }
    }
    let revoked_at = revoked_at.expect("a delta before the revocation");
    let ended = last_chunk_at.max(Instant::now()).duration_since(revoked_at);
    println!(
        "Bedrock stream ended {ended:?} after revocation; {} deltas",
        text.matches("event: content_block_delta").count()
    );
    assert!(
        ended <= Duration::from_secs(2) + Duration::from_millis(500),
        "stream ran {ended:?} past revocation"
    );
    assert!(!text.contains("message_stop"), "the stream was not cut");
}

#[tokio::test]
#[ignore]
async fn bedrock_openai_route_uses_its_api_key() {
    ensure_cloud_provider(
        json!({
            "name": "bedrock-oss", "kind": "bedrock", "region": "us-east-1",
            "api_key": BEDROCK_API_KEY
        }),
        BEDROCK_OSS,
    )
    .await;
    let (env, _, token, _) = cloud_env("bedrock-oss", &[BEDROCK_OSS], "openai").await;
    let before = mock_requests().await.len();
    let resp = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        BEDROCK_OSS,
        1,
        0,
        false,
    )
    .header("x-api-key", &token)
    .header("api-key", &token)
    .send()
    .await
    .unwrap();
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["object"], "chat.completion", "{answer}");

    let r = the_request_since(before).await;
    assert_eq!(r["path"], format!("/model/{BEDROCK_OSS}/converse"), "{r}");
    assert_eq!(
        header(&r, "authorization"),
        format!("Bearer {BEDROCK_API_KEY}"),
        "{r}"
    );
}

#[tokio::test]
#[ignore]
async fn bedrock_cloud_identity_signs_with_the_gateways_credentials() {
    ensure_cloud_provider(
        json!({
            "name": "bedrock-cloud", "kind": "bedrock", "region": "us-east-1",
            "cloud_identity": true
        }),
        BEDROCK_CLOUD_CLAUDE,
    )
    .await;
    let (env, _, token, _) = cloud_env("bedrock-cloud", &[BEDROCK_CLOUD_CLAUDE], "anthropic").await;
    let before = mock_requests().await.len();
    let resp = messages_request(&env, &token, BEDROCK_CLOUD_CLAUDE, 1, 0, false)
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "{answer}");

    let r = the_request_since(before).await;
    assert_eq!(
        r["path"],
        format!("/model/{BEDROCK_CLOUD_CLAUDE}/converse"),
        "{r}"
    );
    let signature = header(&r, "authorization");
    assert!(
        signature.starts_with(&format!(
            "AWS4-HMAC-SHA256 Credential={GATEWAY_ACCESS_KEY}/"
        )) && signature.contains("/us-east-1/bedrock/aws4_request"),
        "{r}"
    );
}

#[tokio::test]
#[ignore]
async fn azure_openai_route_uses_its_api_key_and_is_charged() {
    ensure_cloud_provider(
        json!({
            "name": "azure-openai", "kind": "azure",
            "endpoint": "https://e2e-resource.openai.azure.com", "api_key": AZURE_KEY
        }),
        AZURE_DEPLOYMENT,
    )
    .await;
    let (env, _, token, budget) = cloud_env("azure", &[AZURE_DEPLOYMENT], "openai").await;
    let before = mock_requests().await.len();
    let resp = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        AZURE_DEPLOYMENT,
        1,
        0,
        false,
    )
    .header("x-api-key", &token)
    .header("api-key", &token)
    .send()
    .await
    .unwrap();
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "{answer}");
    // The mock echoes the model it was asked for.
    assert_eq!(answer["model"], AZURE_DEPLOYMENT, "{answer}");

    let r = the_request_since(before).await;
    assert_eq!(
        (&r["method"], &r["path"]),
        (&json!("POST"), &json!("/openai/v1/chat/completions")),
        "{r}"
    );
    assert_eq!(
        header(&r, "authorization"),
        format!("Bearer {AZURE_KEY}"),
        "{r}"
    );
    // 1000 input tokens at $3/M and 1 output at $15/M.
    wait_spent(&budget, "0.003015").await;
}

// What a request costs (plan 1c). agentgateway reports a stream that ends
// early only when it starts (Task 7), so Sekisho charges it from what its
// stream hook relayed: the provider's own counts where its usage events got
// through, else agentgateway's count of the prompt plus the answer text,
// each o200k event counted on its own. The mock reports its usage (1,000
// prompt tokens and one per chunk) at the end of a stream.

/// agentgateway's `tokenize` count of `chat_body`'s one "hi" message.
const OPENAI_PROMPT: i64 = 8;
/// The mock's own prompt count, in its usage event.
const MOCK_PROMPT: i64 = 1_000;

/// Every delta of a full 20-chunk mock answer.
fn all_deltas() -> Vec<String> {
    (0..20).map(|i| format!("t{i} ")).collect()
}

/// The o200k tokens of `deltas`, each counted on its own as the stream hook
/// counts them.
fn o200k(deltas: &[String]) -> i64 {
    deltas.iter().map(|d| count_text(d) as i64).sum()
}

/// The cost at 3 / 15 USD per million tokens, in micro-USD.
fn estimate(prompt: i64, answer: i64) -> i64 {
    3 * prompt + 15 * answer
}

#[tokio::test]
#[ignore]
async fn a_cut_off_stream_is_charged_an_estimate() {
    seed().await;
    let (env, _, token, budget) = cloud_env("cut-off", &[MODEL], "openai").await;
    let request = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        MODEL,
        20,
        100,
        true,
    );
    let stream = unique("cut-off");
    let received = read_then_hang_up(request.header("x-mock-stream-id", &stream), 5).await;
    // From v1.8, agentgateway stops the provider's stream when the client
    // hangs up (#4174, #4285), so the provider's usage never arrives and
    // agentgateway reports nothing: Sekisho charges its own count of the
    // prompt plus the answer it relayed.
    let end = mock_stream_end(&stream).await;
    println!("the mock's stream ended: {end}");
    assert_eq!(end["closed"], true, "{end}");
    assert!(end["sent"].as_u64().unwrap() < 20, "{end}");
    let charge = charged(&budget).await;
    assert!(
        charge > estimate(OPENAI_PROMPT, 0),
        "charged only the prompt"
    );
    assert_between(
        charge,
        estimate(OPENAI_PROMPT, o200k(&received)),
        estimate(OPENAI_PROMPT, o200k(&all_deltas())) - 1,
    );
    // One charge: nothing more once the tally's wait is long over.
    sleep(TALLY_WAIT + Duration::from_secs(5)).await;
    assert_eq!(micro_usd(&spent(&budget).await), charge, "charged twice");
}

/// The address of the `moved-model` service's container on the stack's
/// network.
fn moved_model_ip() -> String {
    let out = std::process::Command::new("docker")
        .args([
            "inspect",
            "-f",
            "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}",
            "sekisho-e2e-moved-model-1",
        ])
        .output()
        .expect("docker");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// agentgateway v1.8 re-resolves an upstream's name at least every 5 s
/// (`config.dns.maxTtl`), so a restarted upstream with a new address is
/// reached again without restarting the gateway (#2810).
#[tokio::test]
#[ignore]
async fn the_gateway_follows_an_upstream_that_moved() {
    seed().await;
    ensure(
        "/api/v1/providers",
        json!({
            "name": "moved", "kind": "openai_compatible",
            "base_url": "http://moved-model:8000/v1",
            "api_key": "moved-key", "allow_private_network": true
        }),
    )
    .await;
    ensure(
        "/api/v1/models",
        json!({ "name": "moved-mock", "provider": "moved", "input_price": "3", "output_price": "15" }),
    )
    .await;
    let (env, _, token, _) = cloud_env("moved", &["moved-mock"], "openai").await;
    let call = || async {
        chat_request(
            &http(),
            &format!("/env/{env}/openai"),
            Some(&token),
            "moved-mock",
            1,
            0,
            false,
        )
        .send()
        .await
        .map(|r| r.status())
    };
    // Answered within 15 s, from wherever an earlier run left it.
    let reached = || async {
        let start = Instant::now();
        loop {
            let status = call().await;
            if matches!(status, Ok(StatusCode::OK)) {
                return start.elapsed();
            }
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "the gateway can't reach moved-model: {status:?}"
            );
            sleep(Duration::from_millis(250)).await;
        }
    };
    reached().await;
    let before = moved_model_ip();

    // A new container replaces it while another holds its old address, so
    // the name now resolves elsewhere. The holders listen on another port,
    // so a call to the old address is refused, not answered. Docker can
    // hand an address back, so it tries up to three times.
    let mut holders = Vec::new();
    let mut after = before.clone();
    for _ in 0..3 {
        compose(&["stop", "moved-model"]);
        let holder = std::process::Command::new("docker")
            .args([
                "run",
                "-d",
                "--rm",
                "--network",
                "sekisho-e2e_default",
                "-e",
                "MOCK_LISTEN=0.0.0.0:8999",
                "--entrypoint",
                "sekisho-mock-model",
                "sekisho-e2e:dev",
            ])
            .output()
            .expect("docker");
        assert!(holder.status.success(), "{holder:?}");
        holders.push(String::from_utf8(holder.stdout).unwrap().trim().to_owned());
        compose(&[
            "up",
            "-d",
            "--no-build",
            "--no-deps",
            "--force-recreate",
            "moved-model",
        ]);
        after = moved_model_ip();
        if after != before {
            break;
        }
    }
    println!("moved-model moved from {before} to {after}");
    assert_ne!(before, after, "the upstream kept its address");

    let took = reached().await;
    println!("reached again after {took:?}");
    for holder in holders {
        let _ = std::process::Command::new("docker")
            .args(["rm", "-f", &holder])
            .output();
    }
}

#[tokio::test]
#[ignore]
async fn a_stream_cut_by_revocation_is_charged_an_estimate() {
    seed().await;
    let (env, id, token, budget) = cloud_env("revoked", &[MODEL], "openai").await;
    let mut resp = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        MODEL,
        20,
        100,
        true,
    )
    .send()
    .await
    .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut text = String::new();
    let mut revoked = false;
    // The stream ends cleanly or with an error once it is cut.
    while let Ok(Some(bytes)) = resp.chunk().await {
        text.push_str(&String::from_utf8_lossy(&bytes));
        if !revoked && deltas(&text).len() >= 3 {
            let (s, _) = admin("POST", &format!("/api/v1/keys/{id}/revoke"), None).await;
            assert_eq!(s, StatusCode::NO_CONTENT);
            revoked = true;
        }
    }
    assert!(revoked && !text.contains("[DONE]"), "not cut: {text}");
    let received = deltas(&text);
    println!("{} deltas before the cut", received.len());
    assert_between(
        charged(&budget).await,
        estimate(OPENAI_PROMPT, o200k(&received)),
        estimate(OPENAI_PROMPT, o200k(&all_deltas())),
    );
}

#[tokio::test]
#[ignore]
async fn a_cut_off_bedrock_stream_is_charged_an_estimate() {
    ensure_bedrock_keys().await;
    let (env, _, token, budget) = cloud_env("bedrock-cut", &[BEDROCK_CLAUDE], "anthropic").await;
    let stream = unique("bedrock-cut");
    let received = read_then_hang_up(
        messages_request(&env, &token, BEDROCK_CLAUDE, 20, 100, true)
            .header("x-mock-stream-id", &stream),
        5,
    )
    .await;
    // As for OpenAI: agentgateway stops Bedrock's stream too, so its usage
    // (sent only at the end by Converse) never arrives. The charge is
    // agentgateway's count of the prompt plus the answer relayed, scaled
    // for Claude: more than the answer alone, less than the whole answer.
    let end = mock_stream_end(&stream).await;
    println!("the mock's stream ended: {end}");
    assert_eq!(end["closed"], true, "{end}");
    assert!(end["sent"].as_u64().unwrap() < 20, "{end}");
    let charge = charged(&budget).await;
    assert_between(
        charge,
        estimate(1, claude(o200k(&received))),
        estimate(MOCK_PROMPT, 20) - 1,
    );
    sleep(TALLY_WAIT + Duration::from_secs(5)).await;
    assert_eq!(micro_usd(&spent(&budget).await), charge, "charged twice");
}

#[tokio::test]
#[ignore]
async fn an_admin_price_wins_over_a_dated_model_name() {
    seed().await;
    ensure(
        "/api/v1/providers",
        json!({
            "name": "mock-openai", "kind": "openai", "base_url": "http://mock-model:8000",
            "api_key": OPENAI_KEY, "allow_private_network": true
        }),
    )
    .await;
    ensure(
        "/api/v1/models",
        json!({ "name": "gpt-4o", "provider": "mock-openai", "input_price": "1", "output_price": "1" }),
    )
    .await;
    let (env, _, token, budget) = cloud_env("dated", &["gpt-4o"], "openai").await;
    let resp = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        "gpt-4o",
        1,
        0,
        false,
    )
    .header("x-mock-model", "gpt-4o-2024-08-06")
    .send()
    .await
    .unwrap();
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["model"], "gpt-4o-2024-08-06", "{answer}");
    // 1000 prompt and 1 answer token at the admin's 1 / 1 USD per million,
    // not the catalog's 2.5 / 10 for the dated name (0.00251).
    wait_spent(&budget, "0.001001").await;
}

// Claude Code's own path: Anthropic's Messages API, streamed, on a built-in
// Anthropic provider. The mock's `message_start` carries the prompt's usage
// (1,000 tokens) and its `message_delta` the output count.

/// An environment on the mock's built-in Anthropic provider, with a $1
/// budget: (env, key id, token, budget id).
async fn claude_env(prefix: &str) -> (String, String, String, String) {
    seed().await;
    ensure(
        "/api/v1/providers",
        json!({
            "name": "mock-anthropic", "kind": "anthropic", "base_url": "http://mock-model:8000",
            "api_key": ANTHROPIC_KEY, "allow_private_network": true
        }),
    )
    .await;
    ensure(
        "/api/v1/models",
        json!({ "name": CLAUDE_MODEL, "provider": "mock-anthropic", "input_price": "3", "output_price": "15" }),
    )
    .await;
    cloud_env(prefix, &[CLAUDE_MODEL], "anthropic").await
}

/// agentgateway's Claude factor for a Claude model without a version,
/// rounded as Sekisho rounds an estimated answer.
fn claude(tokens: i64) -> i64 {
    (tokens as f64 * 1.3).round() as i64
}

#[tokio::test]
#[ignore]
async fn a_cut_off_claude_stream_is_charged_the_providers_count() {
    let (env, _, token, budget) = claude_env("claude-cut").await;
    read_then_hang_up(
        messages_request(&env, &token, CLAUDE_MODEL, 20, 100, true),
        5,
    )
    .await;
    // agentgateway reads on after the hang-up; the stream hook relays the
    // whole answer, its final usage included: 1,000 prompt and 20 answer
    // tokens.
    let spent = charged(&budget).await;
    println!("charged {spent} micro-USD");
    assert_eq!(spent, estimate(MOCK_PROMPT, 20));
}

#[tokio::test]
#[ignore]
async fn a_claude_stream_cut_by_revocation_is_charged_an_estimate() {
    let (env, id, token, budget) = claude_env("claude-revoked").await;
    let mut resp = messages_request(&env, &token, CLAUDE_MODEL, 20, 100, true)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut text = String::new();
    let mut revoked = false;
    while let Ok(Some(bytes)) = resp.chunk().await {
        text.push_str(&String::from_utf8_lossy(&bytes));
        if !revoked && deltas(&text).len() >= 3 {
            let (s, _) = admin("POST", &format!("/api/v1/keys/{id}/revoke"), None).await;
            assert_eq!(s, StatusCode::NO_CONTENT);
            revoked = true;
        }
    }
    assert!(revoked && !text.contains("message_stop"), "not cut: {text}");
    let received = deltas(&text);
    println!("{} deltas before the cut", received.len());
    // The prompt's count from `message_start` (the provider's own), and the
    // answer that reached the client, scaled for Claude.
    let spent = charged(&budget).await;
    println!("charged {spent} micro-USD");
    assert_eq!(spent, estimate(MOCK_PROMPT, claude(o200k(&received))));
}

#[tokio::test]
#[ignore]
async fn a_claude_stream_the_provider_ends_early_is_charged() {
    let (env, _, token, budget) = claude_env("claude-error").await;
    let resp = messages_request(&env, &token, CLAUDE_MODEL, 20, 50, true)
        .header("x-mock-error-after", "5")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let text = resp.text().await.unwrap();
    assert!(text.contains("overloaded_error"), "{text}");
    let received = deltas(&text);
    assert_eq!(received.len(), 5, "{text}");
    let spent = charged(&budget).await;
    println!("charged {spent} micro-USD");
    // The prompt, and the answer the client got: the provider never sent its
    // final count.
    assert_eq!(spent, estimate(MOCK_PROMPT, claude(o200k(&received))));
}

#[tokio::test]
#[ignore]
async fn a_complete_claude_stream_is_charged_the_providers_count() {
    let (env, _, token, budget) = claude_env("claude-full").await;
    let resp = messages_request(&env, &token, CLAUDE_MODEL, 20, 10, true)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let text = resp.text().await.unwrap();
    assert!(text.contains("message_stop"), "{text}");
    // 1,000 prompt and 20 answer tokens, from `message_delta`'s final count.
    let spent = charged(&budget).await;
    println!("charged {spent} micro-USD");
    assert_eq!(spent, estimate(MOCK_PROMPT, 20));
}
