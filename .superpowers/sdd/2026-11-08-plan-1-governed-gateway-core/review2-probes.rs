
// ---- Temporary probes for review 2's Important 3 (not for committing) ----

/// An environment on the mock with a $1 budget and a key: (env, key id, token, budget).
async fn probe_env(prefix: &str) -> (String, String, String, String) {
    seed().await;
    let env = unique(&format!("via-probe-{prefix}"));
    put_env(&env).await;
    let budget = env_budget(&env, "1").await;
    let (id, token) = new_key(&env).await;
    wait_route(&env, &token).await;
    (env, id, token, budget)
}

async fn spent_after_settling(budget: &str) -> String {
    sleep(Duration::from_secs(3)).await;
    spent(budget).await
}

#[tokio::test]
#[ignore]
async fn probe_a_complete_openai_stream() {
    let (env, _, token, budget) = probe_env("full").await;
    let resp = chat_request(&http(), &format!("/env/{env}/openai"), Some(&token), MODEL, 20, 20, true)
        .send()
        .await
        .unwrap();
    let text = resp.text().await.unwrap();
    println!("PROBE complete OpenAI stream: [DONE]={} spent={}", text.contains("[DONE]"), spent_after_settling(&budget).await);
}

#[tokio::test]
#[ignore]
async fn probe_a_dropped_openai_stream() {
    let (env, _, token, budget) = probe_env("drop").await;
    let mut resp = chat_request(&http(), &format!("/env/{env}/openai"), Some(&token), MODEL, 20, 100, true)
        .send()
        .await
        .unwrap();
    let mut text = String::new();
    while let Ok(Some(bytes)) = resp.chunk().await {
        text.push_str(&String::from_utf8_lossy(&bytes));
        if text.matches("\"content\"").count() >= 5 {
            break;
        }
    }
    drop(resp);
    println!("PROBE OpenAI stream dropped after 5 chunks: spent={}", spent_after_settling(&budget).await);
}

#[tokio::test]
#[ignore]
async fn probe_a_revoked_openai_stream() {
    let (env, id, token, budget) = probe_env("revoked").await;
    let mut resp = chat_request(&http(), &format!("/env/{env}/openai"), Some(&token), MODEL, 20, 200, true)
        .send()
        .await
        .unwrap();
    let mut text = String::new();
    let mut revoked = false;
    while let Ok(Some(bytes)) = resp.chunk().await {
        text.push_str(&String::from_utf8_lossy(&bytes));
        if !revoked && text.matches("\"content\"").count() >= 3 {
            let (s, _) = admin("POST", &format!("/api/v1/keys/{id}/revoke"), None).await;
            assert_eq!(s, StatusCode::NO_CONTENT);
            revoked = true;
        }
    }
    println!("PROBE OpenAI stream cut by revocation ({} chunks, [DONE]={}): spent={}", text.matches("\"content\"").count(), text.contains("[DONE]"), spent_after_settling(&budget).await);
}

#[tokio::test]
#[ignore]
async fn probe_a_dropped_bedrock_stream() {
    ensure_bedrock_keys().await;
    let (env, _, token, budget) = cloud_env("probe-bedrock", &[BEDROCK_CLAUDE], "anthropic").await;
    let mut resp = messages_request(&env, &token, BEDROCK_CLAUDE, 20, 100, true)
        .send()
        .await
        .unwrap();
    let mut text = String::new();
    while let Ok(Some(bytes)) = resp.chunk().await {
        text.push_str(&String::from_utf8_lossy(&bytes));
        if text.matches("event: content_block_delta").count() >= 5 {
            break;
        }
    }
    drop(resp);
    println!("PROBE Bedrock (Anthropic) stream dropped after 5 deltas: spent={}", spent_after_settling(&budget).await);
}
