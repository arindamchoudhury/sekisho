//! Plan 6's audit records, against the stack in `e2e/docker-compose.yml`.
//! Nothing reads them through the API yet, so these read the database.

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

fn compose_output(args: &[&str]) -> String {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../e2e/docker-compose.yml");
    let out = Command::new("docker")
        .arg("compose")
        .arg("-f")
        .arg(&file)
        .args(args)
        .output()
        .expect("docker");
    assert!(
        out.status.success(),
        "docker compose {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The audit records whose key or environment is `of`, as JSON rows.
fn rows(column: &str, of: &str) -> Vec<Value> {
    assert!(
        of.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "{of}"
    );
    let sql = format!(
        "select row_to_json(a) from audit_events a where {column} = '{of}' \
         order by occurred_at, id"
    );
    compose_output(&[
        "exec", "-T", "postgres", "psql", "-U", "postgres", "-tAc", &sql,
    ])
    .lines()
    .filter(|line| !line.trim().is_empty())
    .map(|line| serde_json::from_str(line).expect("a JSON row"))
    .collect()
}

fn secret_of(token: &str) -> &str {
    token.splitn(3, '_').nth(2).expect("a sek_ token")
}

/// A refusal reaches the database once its minute of collapsing is over,
/// with what was refused and why, and nothing the caller presented.
#[tokio::test]
#[ignore]
async fn refusals_are_recorded() {
    let (env, key, token) = fresh_env("audit").await;
    let (other, _, other_token) = fresh_env("audit-other").await;
    let (status, body) = admin("POST", &format!("/api/v1/keys/{key}/revoke"), None).await;
    assert!(status.is_success(), "{status} {body}");
    let started = Instant::now();
    loop {
        if chat(&env, &token, 1).await.0 == StatusCode::FORBIDDEN {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "not revoked");
        sleep(Duration::from_millis(100)).await;
    }
    for _ in 0..20 {
        assert_eq!(chat(&env, &token, 1).await.0, StatusCode::FORBIDDEN);
    }
    // Another environment's key.
    assert_eq!(chat(&env, &other_token, 1).await.0, StatusCode::FORBIDDEN);

    let started = Instant::now();
    let (revoked, wrong) = loop {
        let revoked: Vec<Value> = rows("credential_id", &key)
            .into_iter()
            .filter(|r| r["reason"] == "revoked")
            .collect();
        let wrong: Vec<Value> = rows("environment_name", &env)
            .into_iter()
            .filter(|r| r["reason"] == "wrong_environment")
            .collect();
        let total: i64 = revoked.iter().filter_map(|r| r["count"].as_i64()).sum();
        if total >= 21 && !wrong.is_empty() {
            break (revoked, wrong);
        }
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "no rows: {revoked:?} {wrong:?}"
        );
        sleep(Duration::from_secs(5)).await;
    };
    println!("{revoked:#?}\n{wrong:#?}");
    for row in &revoked {
        assert_eq!(row["event"], "auth.refused");
        assert_eq!(row["outcome"], "failure");
        assert_eq!(row["actor_kind"], "person");
        assert_eq!(row["credential_kind"], "key");
        assert_eq!(row["route"], "model");
        assert_eq!(row["environment_name"], json!(env));
    }
    // A request let in just before the revocation reached the hooks is
    // refused by the stream check, which is told no address.
    assert!(
        revoked.iter().any(|r| r["client_address"].is_string()),
        "{revoked:?}"
    );
    assert_eq!(wrong[0]["event"], "access.refused");
    assert_ne!(wrong[0]["environment_name"], json!(other));
    for row in revoked.iter().chain(&wrong) {
        for secret in [secret_of(&token), secret_of(&other_token)] {
            assert!(!row.to_string().contains(secret), "{row}");
        }
    }
}

/// agentgateway's access log writes each request's path; a `?key=` must not
/// be in any line of its log, on an answered request or a refused one.
#[tokio::test]
#[ignore]
async fn a_key_in_the_query_is_not_logged() {
    let (env, _, token) = fresh_env("audit-log").await;
    let query = format!("?key={token}");
    let body = chat_body(MODEL);
    let client = http();
    let model = format!("{GATEWAY}/env/{env}/openai/v1/chat/completions{query}");
    // The gateway passes no query but its own two, so a `?key=` on a model
    // route is refused: by the gateway with a credential, by Sekisho without.
    let refused = client
        .post(&model)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let refused = client.post(&model).json(&body).send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    for path in ["mcp", "a2a/nosuch"] {
        for bearer in [Some(&token), None] {
            let mut request = client
                .post(format!("{GATEWAY}/env/{env}/{path}{query}"))
                .header("accept", "application/json, text/event-stream")
                .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
            if let Some(bearer) = bearer {
                request = request.bearer_auth(bearer);
            }
            request.send().await.unwrap().bytes().await.unwrap();
        }
    }
    sleep(Duration::from_secs(2)).await;

    let log = compose_output(&["logs", "--no-color", "agentgateway"]);
    let ours: Vec<&str> = log.lines().filter(|l| l.contains(&env)).collect();
    // The requests are there to be read: the check below is not vacuous.
    for path in ["openai/v1/chat/completions", "/mcp", "/a2a/nosuch"] {
        assert!(
            ours.iter()
                .any(|l| l.contains("http.path=") && l.contains(path)),
            "no access log line for {path}: {ours:#?}"
        );
    }
    let secret = secret_of(&token);
    let leaked: Vec<&str> = log.lines().filter(|l| l.contains(secret)).collect();
    assert!(leaked.is_empty(), "{leaked:#?}");
}

/// A refused request costs about what an allowed one without hooks does: the
/// record is queued, never written while the caller waits. Run alone.
#[tokio::test]
#[ignore]
async fn refusals_keep_the_hook_fast() {
    seed().await;
    let (id, token) = new_key("data-team").await;
    wait_route("data-team", &token).await;
    let (status, body) = admin("POST", &format!("/api/v1/keys/{id}/revoke"), None).await;
    assert!(status.is_success(), "{status} {body}");
    let client = http();
    let time = async |path: &str, token: Option<&str>, expect: StatusCode| {
        let started = Instant::now();
        let resp = chat_request(&client, path, token, MODEL, 1, 0, false)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), expect, "{path}");
        resp.bytes().await.unwrap();
        started.elapsed()
    };
    sleep(Duration::from_secs(2)).await;
    let refused = StatusCode::FORBIDDEN;
    for _ in 0..5 {
        time("/bare/openai", None, StatusCode::OK).await; // warm up
        time("/env/data-team/openai", Some(&token), refused).await;
    }
    let (mut bare, mut hooked) = (Vec::new(), Vec::new());
    for _ in 0..40 {
        bare.push(time("/bare/openai", None, StatusCode::OK).await);
        hooked.push(time("/env/data-team/openai", Some(&token), refused).await);
    }
    let (bare, hooked) = (median(bare), median(hooked));
    println!("median without hooks {bare:?}, refused {hooked:?}");
    assert!(
        hooked.saturating_sub(bare) < Duration::from_millis(5),
        "a refusal adds {:?}",
        hooked.saturating_sub(bare)
    );
}
