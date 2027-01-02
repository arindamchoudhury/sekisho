//! Plan 6's records of model calls (D364), against the stack in
//! `e2e/docker-compose.yml`: one row for each request, with what it was
//! charged. These read the database.

use std::time::Duration;

use reqwest::StatusCode;
use sekisho_e2e::*;
use sekisho_hooks::tokens::count_text;
use serde_json::{Value, json};
use tokio::time::sleep;

/// Models agentgateway's catalog prices under `togetherai`: at $2 / $10 with
/// cache reads at $0.20, and at $0.32 / $1.28 without a price for them.
const CATALOG_MODEL: &str = "moonshotai/Kimi-K3.1-Pro";
const NO_CACHE_PRICE: &str = "Qwen/Qwen3.7-Plus";
/// A model whose host isn't there.
const GONE_MODEL: &str = "spend-gone";

const TOKENS: [&str; 4] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
];
const COSTS: [&str; 5] = [
    "cost_input",
    "cost_output",
    "cost_cache_read",
    "cost_cache_write",
    "cost_total",
];

fn pick<const N: usize>(row: &Value, columns: &[&str; N]) -> [Value; N] {
    columns.map(|c| {
        row.get(c)
            .unwrap_or_else(|| panic!("no column {c}: {row}"))
            .clone()
    })
}

/// An environment labelled `cost-centre: 4711` for `models`, with a $1
/// budget and a key: its name, the key's ID, the token and the budget.
async fn labelled_env(prefix: &str, models: &[&str]) -> (String, String, String, String) {
    let env = unique(&format!("via-{prefix}"));
    let (status, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({
            "models": models, "access_groups": [GROUP], "labels": { "cost-centre": "4711" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let budget = env_budget(&env, "1").await;
    let (key, token) = new_key(&env).await;
    wait_route(&env, &token).await;
    (env, key, token, budget)
}

fn chat_as_client(env: &str, token: &str, model: &str, stream: bool) -> reqwest::RequestBuilder {
    chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(token),
        model,
        20,
        0,
        stream,
    )
}

/// What the client says of itself is on the row, and can't cost Sekisho the
/// charge: a header sent twice is a list to agentgateway, which would drop
/// a descriptor that read it.
#[tokio::test]
#[ignore]
async fn each_model_call_is_one_row_with_what_was_charged() {
    seed().await;
    ensure(
        "/api/v1/providers",
        json!({
            "name": "spend-together", "preset": "togetherai",
            "base_url": "http://mock-model:8000/v1", "allow_private_network": true,
            "api_key": "e2e-spend-key"
        }),
    )
    .await;
    for model in [CATALOG_MODEL, NO_CACHE_PRICE] {
        ensure(
            "/api/v1/models",
            json!({ "name": model, "provider": "spend-together" }),
        )
        .await;
    }
    let models = [CATALOG_MODEL, NO_CACHE_PRICE, MODEL];
    let (env, key, token, budget) = labelled_env("spend", &models).await;

    let answer = chat_as_client(&env, &token, CATALOG_MODEL, false)
        .header("x-mock-cached", "600")
        .header("user-agent", "claude-cli/2.1.300 (external, cli)")
        .header("user-agent", "second/1.0")
        .header("x-sekisho-tool", "claude-code")
        .header("x-claude-code-session-id", "session-1")
        .header(
            "traceparent",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    let calls = wait_model_calls(&env, 1).await;
    println!("{:#}", calls[0]);
    let first = &calls[0];
    // 400 tokens at $2 a million, 600 from the cache at $0.20 and 20 at $10.
    // The host gives no count of cache writes.
    assert_eq!(
        pick(first, &TOKENS),
        [json!(400), json!(20), json!(600), Value::Null]
    );
    assert_eq!(first["priced_by"], "catalog");
    assert_eq!(
        pick(first, &COSTS),
        [
            json!(800),
            json!(200),
            json!(120),
            Value::Null,
            json!(1_120)
        ]
    );
    wait_charged(&budget, 1_120).await;
    assert_eq!(first["estimated"], false);
    assert_eq!(first["status"], 200);
    assert_eq!(first["provider"], "spend-together");
    assert_eq!(first["model"], CATALOG_MODEL);
    assert_eq!(first["key_id"], json!(key));
    assert_eq!(first["actor_kind"], "person");
    assert!(first["actor_name"].is_string(), "{first}");
    assert_eq!(first["labels"], json!({ "cost-centre": "4711" }));
    assert_eq!(first["tool_name"], "claude-code");
    assert_eq!(first["tool_version"], "2.1.300");
    assert_eq!(first["tool_session"], "session-1");
    assert_eq!(first["user_agent"], "claude-cli/2.1.300 (external, cli)");
    assert_eq!(first["trace_id"], "4bf92f3577b34da6a3ce929d0e0e4736");

    // A stream at the admin's prices, from a client that says nothing.
    read_stream(chat_as_client(&env, &token, MODEL, true)).await;
    let calls = wait_model_calls(&env, 2).await;
    let second = &calls[1];
    assert_eq!(second["priced_by"], "admin");
    assert_eq!(second["cost_total"], 1_000 * 3 + 20 * 15);
    assert_eq!(pick(second, &["cost_input", "cost_output"]), [3_000, 300]);
    assert_eq!(second["status"], 200);
    assert_eq!(second["tool_name"], "unknown");
    assert_eq!(second["tool_session"], Value::Null);
    assert_eq!(second["trace_id"], Value::Null);
    wait_charged(&budget, 1_120 + 3_300).await;

    // Cache reads the catalog has no price for are billed as input: what
    // they cost by themselves isn't known.
    let answer = chat_as_client(&env, &token, NO_CACHE_PRICE, false)
        .header("x-mock-cached", "600")
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    let calls = wait_model_calls(&env, 3).await;
    println!("{:#}", calls[2]);
    assert_eq!(calls[2]["cache_read_tokens"], 600);
    assert_eq!(
        pick(&calls[2], &COSTS),
        [json!(320), json!(26), Value::Null, Value::Null, json!(346)]
    );

    for call in &calls {
        let call = call.to_string();
        assert!(!call.contains(token.splitn(3, '_').nth(2).unwrap()));
        assert!(!call.contains("e2e-spend-key"));
    }
}

/// A request that failed is a row too: with the provider's status, or with
/// none when there was no provider to answer. A stream cut off is an
/// estimate. Counting tokens is no model call.
#[tokio::test]
#[ignore]
async fn errors_estimates_and_counts_are_told_apart() {
    seed().await;
    ensure(
        "/api/v1/providers",
        json!({
            "name": "spend-gone", "kind": "openai_compatible",
            "base_url": "http://mock-model:9/v1", "api_key": "e2e-spend-key",
            "allow_private_network": true
        }),
    )
    .await;
    ensure(
        "/api/v1/models",
        json!({
            "name": GONE_MODEL, "provider": "spend-gone", "input_price": "3",
            "output_price": "15"
        }),
    )
    .await;
    let (env, _, token, budget) = labelled_env("spend-err", &[GONE_MODEL, MODEL]).await;

    let count = http()
        .post(format!(
            "{GATEWAY}/env/{env}/anthropic/v1/messages/count_tokens"
        ))
        .bearer_auth(&token)
        .header("anthropic-version", "2023-06-01")
        .json(&json!({ "model": MODEL, "messages": [{ "role": "user", "content": "hi" }] }))
        .send()
        .await
        .unwrap();
    assert_eq!(count.status(), StatusCode::OK);
    for (n, (model, stream)) in [(MODEL, false), (MODEL, true), (GONE_MODEL, false)]
        .into_iter()
        .enumerate()
    {
        let answer = chat_as_client(&env, &token, model, stream)
            .header("x-mock-status", "429")
            .send()
            .await
            .unwrap();
        let answered = answer.status().as_u16();
        assert!(answered >= 400, "{model}: {answered}");
        let calls = wait_model_calls(&env, n + 1).await;
        let call = &calls[n];
        println!("{model}, stream {stream}: the client got {answered}: {call:#}");
        assert_eq!(call["model"], model);
        assert_eq!(call["priced_by"], "unpriced");
        assert_eq!(call["estimated"], false);
        assert!(pick(call, &COSTS).iter().all(Value::is_null), "{call}");
        let status = match model {
            MODEL => json!(429),
            _ => Value::Null, // agentgateway's own error
        };
        assert_eq!(call["status"], status);
    }
    assert_eq!(micro_usd(&spent(&budget).await), 0);

    let cut = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        MODEL,
        20,
        100,
        true,
    );
    read_then_hang_up(cut, 5).await;
    let calls = wait_model_calls(&env, 4).await;
    let call = &calls[3];
    println!("cut off: {call:#}");
    assert_eq!(call["estimated"], true);
    assert_eq!(call["priced_by"], "admin");
    assert_eq!(call["status"], 200);
    wait_charged(&budget, call["cost_total"].as_i64().unwrap()).await;
    // Nothing else comes for any of them.
    sleep(Duration::from_secs(7)).await;
    assert_eq!(wait_model_calls(&env, 4).await.len(), 4);
}

/// A host that sends the usage so far in every chunk (vLLM's
/// `continuous_usage_stats`): agentgateway reports the first one it sees, so
/// the answer's own last count decides.
#[tokio::test]
#[ignore]
async fn a_host_that_sends_running_usage_is_charged_its_last() {
    seed().await;
    let (env, _, token, budget) = labelled_env("spend-running", &[MODEL]).await;
    let whole = chat_request(
        &http(),
        &format!("/env/{env}/openai"),
        Some(&token),
        MODEL,
        20,
        20,
        true,
    );
    read_stream(whole.header("x-mock-usage", "running")).await;
    let calls = wait_model_calls(&env, 1).await;
    println!("whole: {:#}", calls[0]);
    assert_eq!(calls[0]["input_tokens"], 1_000);
    assert_eq!(calls[0]["output_tokens"], 20);
    assert_eq!(calls[0]["cost_total"], 1_000 * 3 + 20 * 15);
    assert_eq!(calls[0]["estimated"], false);
    wait_charged(&budget, 3_300).await;
}

/// An answer that comes whole from a host that gives no usage: its text is
/// counted. A compressed one's too, since agentgateway decompresses it for the
/// stream hook, and compresses it again for the client.
#[tokio::test]
#[ignore]
async fn a_whole_answer_without_usage_is_charged_for_its_text() {
    seed().await;
    let (env, _, token, budget) = labelled_env("spend-whole", &[MODEL]).await;
    for encoding in [None, Some("gzip")] {
        let mut request = chat_as_client(&env, &token, MODEL, false).header("x-mock-usage", "none");
        if let Some(encoding) = encoding {
            request = request
                .header("x-mock-encoding", encoding)
                .header("accept-encoding", encoding);
        }
        let answer = request.send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        let encoded = answer.headers().get("content-encoding");
        assert_eq!(encoded.map(|e| e.to_str().unwrap()), encoding);
        let body = answer.bytes().await.unwrap();
        assert_eq!(body.starts_with(b"\x1f\x8b"), encoding.is_some());
    }
    let text: String = (0..20).map(|i| format!("t{i} ")).collect();
    let output = count_text(&text) as i64;
    let calls = wait_model_calls(&env, 2).await;
    println!("whole, without usage: {:#}", json!(calls));
    for call in &calls {
        // The prompt is agentgateway's own count of it.
        assert_eq!(pick(call, &["input_tokens", "output_tokens"]), [8, output]);
        assert_eq!(call["cost_total"], 8 * 3 + output * 15);
        assert_eq!(call["estimated"], true);
        assert_eq!(call["status"], 200);
    }
    wait_charged(&budget, 2 * (8 * 3 + output * 15)).await;
}

/// Two replicas, with the stream guard in one and the rate-limit service in
/// the other: whatever becomes of an answer, it is one row and one charge,
/// for what a single replica would charge.
#[tokio::test]
#[ignore]
async fn two_replicas_charge_each_request_once() {
    let (claude_env, _, claude_token, _) = claude_env("spend-two-claude").await;
    let (env, _, token, _) = labelled_env("spend-two", &[MODEL]).await;
    let _apart = TwoReplicas::start().await;
    wait_route(&env, &token).await;
    wait_route_at(&claude_env, &claude_token, "anthropic").await;

    // A Claude stream that breaks off, after `message_start` with its count of
    // one token: by the provider, and by the client.
    let messages =
        |interval| messages_request(&claude_env, &claude_token, CLAUDE_MODEL, 20, interval, true);
    let text = read_stream(messages(50).header("x-mock-error-after", "5")).await;
    assert!(text.contains("overloaded_error"), "{text}");
    let broken = claude(o200k(&deltas(&text)));
    let read = read_then_hang_up(messages(200), 5).await;
    let calls = wait_model_calls(&claude_env, 2).await;
    println!("Claude, broken off: {:#}", json!(calls));
    assert_eq!(calls[0]["output_tokens"], broken);
    assert_eq!(calls[0]["estimated"], true);
    // What was read, and what was on its way when the client left; or all of
    // it, where agentgateway reads on.
    let left = calls[1]["output_tokens"].as_i64().unwrap();
    assert!((o200k(&read)..=30).contains(&left), "{left} of {read:?}");
    for call in &calls {
        let output = call["output_tokens"].as_i64().unwrap();
        assert_eq!(call["input_tokens"], 1_000);
        assert_eq!(call["cost_total"], 1_000 * 3 + output * 15);
        assert_eq!(call["status"], 200);
        assert_eq!(call["actor_kind"], "person");
        assert!(call["key_id"].is_string(), "{call}");
    }

    // Without any usage: a stream that breaks off, and a whole one from a host
    // that gives none. The prompt is agentgateway's own count of it.
    let chat = |interval| {
        let path = format!("/env/{env}/openai");
        chat_request(&http(), &path, Some(&token), MODEL, 20, interval, true)
    };
    let read = read_then_hang_up(chat(200), 5).await;
    let whole = read_stream(chat(0).header("x-mock-usage", "none")).await;
    let calls = wait_model_calls(&env, 2).await;
    println!("without usage: {:#}", json!(calls));
    for call in &calls {
        assert_eq!(call["input_tokens"], 8);
        assert_eq!(call["estimated"], true);
        assert_eq!(call["priced_by"], "admin");
        assert_eq!(call["status"], 200);
    }
    let left = calls[0]["output_tokens"].as_i64().unwrap();
    assert!((o200k(&read)..60).contains(&left), "{left} of {read:?}");
    assert_eq!(calls[1]["output_tokens"], o200k(&deltas(&whole)));

    // Answers with their usage: a buffered one, a stream, and one whose host
    // sends the usage so far in every chunk.
    let buffered = chat_as_client(&env, &token, MODEL, false);
    assert_eq!(buffered.send().await.unwrap().status(), StatusCode::OK);
    read_stream(chat(0)).await;
    read_stream(chat(20).header("x-mock-usage", "running")).await;
    let calls = wait_model_calls(&env, 5).await;
    println!("with usage: {:#}", json!(calls[2..]));
    for call in &calls[2..] {
        assert_eq!(pick(call, &["input_tokens", "output_tokens"]), [1_000, 20]);
        assert_eq!(call["cost_total"], 3_300);
        assert_eq!(call["estimated"], false);
    }
    // Neither replica adds anything later, not even at its next looks at the
    // reports it keeps.
    sleep(Duration::from_secs(70)).await;
    assert_eq!(wait_model_calls(&claude_env, 2).await.len(), 2);
    assert_eq!(wait_model_calls(&env, 5).await.len(), 5);
}
