//! Plan 6's audit records, against the stack in `e2e/docker-compose.yml`.
//! Nothing reads them through the API yet, so these read the database.

use std::time::Duration;

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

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
        let revoked: Vec<Value> = audit_rows("credential_id", &key)
            .into_iter()
            .filter(|r| r["reason"] == "revoked")
            .collect();
        let wrong: Vec<Value> = audit_rows("environment_name", &env)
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

/// What an admin does to a person's key is about the person: they are the
/// target, the admin the actor, and the row has the key before and after.
#[tokio::test]
#[ignore]
async fn an_admin_revoking_a_persons_key_is_recorded() {
    seed().await;
    let env = unique("audit-key");
    put_env(&env).await;
    let address = format!("{}@example.com", unique("audited"));
    let (person, password) = invite(&admin_token().await, &address, &[GROUP]).await;
    let theirs = sign_in(&address, &password).await;
    let body = json!({"environment": env, "name": "laptop"});
    let (status, made) = by(&theirs.access, "POST", "/api/v1/me/keys", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let (key, token) = (
        made["id"].as_str().unwrap(),
        made["token"].as_str().unwrap(),
    );
    let (_, me) = admin("GET", "/api/v1/me", None).await;
    // Revoking it again changes nothing, so it is one record.
    for _ in 0..2 {
        let (status, body) = admin("POST", &format!("/api/v1/keys/{key}/revoke"), None).await;
        assert!(status.is_success(), "{status} {body}");
    }

    // A change is recorded with the change: there is nothing to wait for.
    let rows = audit_rows("target_id", &person.to_string());
    let of = |event: &str| -> Vec<&Value> { rows.iter().filter(|r| r["event"] == event).collect() };
    let (created, revoked) = (of("key.created"), of("key.revoked"));
    assert_eq!((created.len(), revoked.len()), (1, 1), "{rows:#?}");
    assert_eq!(created[0]["actor_id"], json!(person));
    let row = revoked[0];
    assert_eq!(row["target_kind"], "person");
    assert_eq!(row["target_name"], json!(address));
    assert_eq!(row["actor_kind"], "person");
    assert_eq!(row["actor_id"], me["id"]);
    assert_eq!(row["actor_name"], me["email"]);
    assert_eq!(row["credential_kind"], "session");
    assert_eq!(row["environment_name"], json!(env));
    assert_eq!(row["details"]["key_id"], json!(key));
    assert_eq!(row["details"]["key_name"], "laptop");
    assert_eq!(row["before"]["revoked"], false);
    assert_eq!(row["after"]["revoked"], true);
    for row in &rows {
        for secret in [secret_of(token), password.as_str()] {
            assert!(!row.to_string().contains(secret), "{}", row["event"]);
        }
    }
}

/// A quarantine and its lifting say who did it, to which entry and to which
/// revision of it. `sekisho serve` copied the quarantines from before the
/// audit recorded them when it started, once.
#[tokio::test]
#[ignore]
async fn a_quarantine_is_recorded() {
    let (repo, source, pdf) = (unique("aq"), unique("aq"), unique("pdf"));
    let file = format!("---\nname: {pdf}\ndescription: Reads PDFs.\n---\nReads PDFs.\n");
    let commit = git_commit(&repo, &[(&format!("{pdf}/SKILL.md"), &file)]).await;
    let report = add_source(&source, "skills", &repo).await;
    assert_eq!(report["outcome"], "ok", "{report}");
    let entry = format!("/api/v1/catalog/skills/{source}/{pdf}");
    let (_, body) = admin("GET", &entry, None).await;
    let digest = body["applied"]["digest"].clone();
    assert!(digest.is_string(), "{body}");
    let path = format!("{entry}/quarantine");
    let reason = json!({"reason": "Leaks data."});
    for (method, body) in [("POST", Some(reason)), ("DELETE", None)] {
        let (status, body) = admin(method, &path, body).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    let (_, me) = admin("GET", "/api/v1/me", None).await;
    let name = format!("skills/{source}/{pdf}");
    let rows = audit_rows("target_name", &name);
    let events: Vec<&Value> = rows.iter().map(|r| &r["event"]).collect();
    assert_eq!(
        events,
        [
            "catalog.entry_quarantined",
            "catalog.entry_quarantine_lifted"
        ],
        "{rows:#?}"
    );
    for row in &rows {
        assert_eq!(row["actor_kind"], "person");
        assert_eq!(row["actor_id"], me["id"]);
        assert_eq!(row["actor_name"], me["email"]);
        assert_eq!(row["credential_kind"], "session");
        assert_eq!(row["target_kind"], "skill");
        assert_eq!(
            row["details"],
            json!({"reason": "Leaks data.", "commit": commit, "digest": digest})
        );
    }

    let copied = compose_output(&[
        "exec",
        "-T",
        "postgres",
        "psql",
        "-U",
        "postgres",
        "-tAc",
        "select count(*) from install_settings where name = 'audit_quarantine_backfilled'",
    ]);
    assert_eq!(copied.trim(), "1");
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
