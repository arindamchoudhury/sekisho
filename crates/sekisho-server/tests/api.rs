//! The admin API and the gateway agents' endpoint, called by an admin's
//! session.

mod common;

use std::time::{Duration, Instant};

use common::*;
use sekisho_core::money::MicroUsd;
use sekisho_server::app::{RETENTION_EVERY, start_retention};
use serde_json::{Value, json};
use uuid::Uuid;

#[tokio::test]
async fn gateway_config_needs_gateway_token() {
    let app = app().await;
    for token in [None, Some(BOOTSTRAP)] {
        let r = app
            .call("GET", "/internal/gateway/config", token, None)
            .await;
        assert_eq!(
            (r.status, &r.body["error"]),
            (401, &json!("unauthorized")),
            "{token:?}"
        );
    }
    // The publisher wrote a first config at start: no environments yet, still valid.
    let r = app
        .call(
            "GET",
            "/internal/gateway/config?after=0",
            Some(GATEWAY),
            None,
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(
        sekisho_gateway::validate(r.body["yaml"].as_str().unwrap()),
        Ok(())
    );
    let bad = app
        .call(
            "GET",
            "/internal/gateway/config?after=soon",
            Some(GATEWAY),
            None,
        )
        .await;
    assert_eq!(
        (bad.status, &bad.body["error"]),
        (400, &json!("bad_request"))
    );
}

#[tokio::test]
async fn provider_key_never_returned() {
    let app = app().await;
    let created = app
        .admin(
            "POST",
            "/api/v1/providers",
            Some(
                json!({ "name": "anthropic", "kind": "anthropic", "api_key": "sk-ant-secret-123" }),
            ),
        )
        .await;
    assert_eq!(created.status, 201, "{}", created.text);
    assert_eq!(
        (
            &created.body["name"],
            &created.body["kind"],
            &created.body["base_url"]
        ),
        (&json!("anthropic"), &json!("anthropic"), &Value::Null)
    );
    let listed = app.admin("GET", "/api/v1/providers", None).await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
    for text in [&created.text, &listed.text] {
        assert!(
            !text.contains("api_key") && !text.contains("sk-ant-secret-123"),
            "{text}"
        );
    }
}

/// Rotating a provider's key republishes the gateway config with the new
/// key; the key is never echoed back.
#[tokio::test]
async fn provider_key_rotation_reaches_the_gateway() {
    let app = app().await;
    app.provider_and_model().await;
    assert_eq!(app.put_env("data-team", &["mock-model"]).await.status, 200);
    let settled = app.settled_version().await;

    let r = app
        .admin(
            "PATCH",
            "/api/v1/providers/mock",
            Some(json!({ "api_key": "rotated-key-456" })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(
        (&r.body["name"], &r.body["base_url"]),
        (&json!("mock"), &json!("http://mock:8000/v1"))
    );
    assert!(
        !r.text.contains("api_key") && !r.text.contains("rotated-key-456"),
        "{}",
        r.text
    );
    let c = app
        .call(
            "GET",
            &format!("/internal/gateway/config?after={settled}"),
            Some(GATEWAY),
            None,
        )
        .await;
    assert_eq!(c.status, 200, "no new version after the rotation");
    let yaml = c.body["yaml"].as_str().unwrap();
    assert!(yaml.contains("rotated-key-456") && !yaml.contains("mock-secret-key"));

    // A compatible provider keeps its URL; the kind and name never change.
    let r = app
        .admin(
            "PATCH",
            "/api/v1/providers/mock",
            Some(json!({ "base_url": null })),
        )
        .await;
    assert_eq!(
        (r.status, &r.body["fields"][0]["field"]),
        (422, &json!("base_url")),
        "{}",
        r.text
    );
    let r = app
        .admin(
            "PATCH",
            "/api/v1/providers/mock",
            Some(json!({ "kind": "openai" })),
        )
        .await;
    assert_eq!(
        (r.status, &r.body["error"]),
        (400, &json!("bad_request")),
        "{}",
        r.text
    );
    let r = app
        .admin(
            "PATCH",
            "/api/v1/providers/nope",
            Some(json!({ "api_key": "k" })),
        )
        .await;
    assert_eq!(r.status, 404, "{}", r.text);
}

#[tokio::test]
async fn validation_errors_are_422_with_fields() {
    let app = app().await;
    let r = app.put_env("data-team", &["gpt-5"]).await;
    assert_eq!(r.status, 422, "{}", r.text);
    assert_eq!(r.body["error"], "validation");
    assert_eq!(r.body["fields"][0]["field"], "models[0]");
    assert!(r.body["message"].is_string());

    let kind = app
        .admin(
            "POST",
            "/api/v1/providers",
            Some(json!({ "name": "x", "kind": "openAI", "api_key": "k" })),
        )
        .await;
    assert_eq!(
        (kind.status, &kind.body["fields"][0]["field"]),
        (422, &json!("kind"))
    );
    let name = app
        .admin(
            "POST",
            "/api/v1/providers",
            Some(json!({ "name": "Bad_Name", "kind": "openai", "api_key": "k" })),
        )
        .await;
    assert_eq!(
        (name.status, &name.body["fields"][0]["field"]),
        (422, &json!("name"))
    );
    let version = app
        .admin(
            "PUT",
            "/api/v1/environments/data-team",
            Some(json!({ "api_version": "sekisho/v2" })),
        )
        .await;
    assert_eq!(
        (version.status, &version.body["fields"][0]["field"]),
        (422, &json!("api_version"))
    );

    let malformed = app
        .http
        .post(format!("{}/api/v1/providers", app.base))
        .bearer_auth(&app.token)
        .header("content-type", "application/json")
        .body("{")
        .send()
        .await
        .unwrap();
    assert_eq!(malformed.status().as_u16(), 400);
    let body: Value = malformed.json().await.unwrap();
    assert_eq!(body["error"], "bad_request");
    // A name that cannot exist is simply not found.
    let r = app
        .admin("GET", "/api/v1/environments/Not_A_Name", None)
        .await;
    assert_eq!((r.status, &r.body["error"]), (404, &json!("not_found")));
}

#[tokio::test]
async fn providers_models_and_environments_round_trip() {
    let app = app().await;
    app.provider_and_model().await;
    let dup = app
        .admin(
            "POST",
            "/api/v1/providers",
            Some(json!({ "name": "mock", "kind": "openai", "api_key": "k" })),
        )
        .await;
    assert_eq!((dup.status, &dup.body["error"]), (409, &json!("conflict")));

    let models = app.admin("GET", "/api/v1/models", None).await;
    assert_eq!(
        models.body,
        json!([{
            "id": models.body[0]["id"], "name": "mock-model", "provider": "mock",
            "provider_kind": "openai_compatible", "input_price": "3", "output_price": "15",
            "cache_read_price": null, "cache_write_price": null
        }])
    );

    let put = app
        .admin("PUT", "/api/v1/environments/data-team", Some(json!({
            "api_version": "sekisho/v1alpha1", "description": "Data team", "notice": "Be kind.", "access_groups": ["data"], "models": ["mock-model"],
            "owner": app.owner
        })))
        .await;
    assert_eq!(put.status, 200, "{}", put.text);
    let got = app
        .admin("GET", "/api/v1/environments/data-team", None)
        .await;
    assert_eq!(got.body, put.body);
    assert_eq!(
        (
            &got.body["api_version"],
            &got.body["name"],
            &got.body["models"],
            &got.body["access_groups"]
        ),
        (
            &json!("sekisho/v1alpha1"),
            &json!("data-team"),
            &json!(["mock-model"]),
            &json!(["data"])
        )
    );
    assert!(got.body["created_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        app.admin("GET", "/api/v1/environments", None)
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let in_use = app.admin("DELETE", "/api/v1/models/mock-model", None).await;
    assert_eq!(
        (in_use.status, &in_use.body["error"]),
        (409, &json!("in_use"))
    );
    assert!(
        in_use.body["message"]
            .as_str()
            .unwrap()
            .contains("data-team")
    );
    assert_eq!(
        app.admin("DELETE", "/api/v1/environments/data-team", None)
            .await
            .status,
        204
    );
    assert_eq!(
        app.admin("DELETE", "/api/v1/models/mock-model", None)
            .await
            .status,
        204
    );
    assert_eq!(
        app.admin("DELETE", "/api/v1/providers/mock", None)
            .await
            .status,
        204
    );
    for path in [
        "/api/v1/providers/mock",
        "/api/v1/models/mock-model",
        "/api/v1/environments/data-team",
    ] {
        let r = app.admin("DELETE", path, None).await;
        assert_eq!(
            (r.status, &r.body["error"]),
            (404, &json!("not_found")),
            "{path}"
        );
    }
}

#[tokio::test]
async fn key_token_shown_once() {
    let app = app().await;
    assert_eq!(app.put_env("data-team", &[]).await.status, 200);
    let created = app.owners_key("data-team", "ci").await;
    let token = created.body["token"].as_str().unwrap().to_owned();
    let id = created.body["id"].as_str().unwrap().to_owned();
    assert!(token.starts_with(&format!("sek_{id}_")));
    assert_eq!(created.body["state"], "active");

    let listed = app
        .admin("GET", "/api/v1/environments/data-team/keys", None)
        .await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
    assert!(listed.body[0].get("token").is_none());
    assert!(!listed.text.contains(&token));

    assert_eq!(
        app.admin("POST", &format!("/api/v1/keys/{id}/suspend"), None)
            .await
            .status,
        204
    );
    assert_eq!(
        app.admin("GET", "/api/v1/environments/data-team/keys", None)
            .await
            .body[0]["state"],
        "suspended"
    );
    assert_eq!(
        app.admin("POST", &format!("/api/v1/keys/{id}/resume"), None)
            .await
            .status,
        204
    );
    assert_eq!(
        app.admin("POST", &format!("/api/v1/keys/{id}/revoke"), None)
            .await
            .status,
        204
    );
    assert_eq!(
        app.admin("GET", "/api/v1/environments/data-team/keys", None)
            .await
            .body[0]["state"],
        "revoked"
    );
    let resume = app
        .admin("POST", &format!("/api/v1/keys/{id}/resume"), None)
        .await;
    assert_eq!(
        (resume.status, &resume.body["error"]),
        (409, &json!("conflict"))
    );
    assert_eq!(
        app.admin("POST", "/api/v1/keys/aaaaaaaaaaaa/revoke", None)
            .await
            .status,
        404
    );
    assert_eq!(
        app.admin("POST", &format!("/api/v1/keys/{id}/explode"), None)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn budgets_and_status() {
    let app = app().await;
    assert_eq!(app.put_env("data-team", &[]).await.status, 200);
    let created = app
        .admin("POST", "/api/v1/budgets", Some(json!({
            "name": "team", "scope": "environment", "environment": "data-team", "limit": "0.01", "window": "month", "calendar": true
        })))
        .await;
    assert_eq!(created.status, 201, "{}", created.text);
    assert_eq!(
        (
            &created.body["scope"],
            &created.body["environment"],
            &created.body["limit"],
            &created.body["window"],
            &created.body["calendar"]
        ),
        (
            &json!("environment"),
            &json!("data-team"),
            &json!("0.01"),
            &json!("month"),
            &json!(true)
        )
    );
    let id: Uuid = created.body["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        app.admin("GET", "/api/v1/budgets", None)
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let status = app
        .admin("GET", &format!("/api/v1/budgets/{id}/status"), None)
        .await;
    assert_eq!(
        (&status.body["spent"], &status.body["exhausted"]),
        (&json!("0"), &json!(false))
    );
    assert!(status.body["resets_at"].as_str().unwrap().ends_with('Z'));
    app.store
        .charge(&[id], MicroUsd(13_500), time::OffsetDateTime::now_utc())
        .await
        .unwrap();
    let status = app
        .admin("GET", &format!("/api/v1/budgets/{id}/status"), None)
        .await;
    assert_eq!(
        (
            &status.body["spent"],
            &status.body["exhausted"],
            &status.body["budget"]["name"]
        ),
        (&json!("0.0135"), &json!(true), &json!("team"))
    );

    for (body, field) in [
        (
            json!({ "name": "x", "scope": "key", "limit": "1", "window": "day", "calendar": true }),
            "key",
        ),
        (
            json!({ "name": "x", "scope": "person", "person": app.owner, "limit": "lots", "window": "day", "calendar": true }),
            "limit",
        ),
        (
            json!({ "name": "x", "scope": "team", "limit": "1", "window": "day", "calendar": true }),
            "scope",
        ),
        (
            json!({ "name": "x", "scope": "person", "person": app.owner, "limit": "1", "window": "year", "calendar": true }),
            "window",
        ),
    ] {
        let r = app.admin("POST", "/api/v1/budgets", Some(body)).await;
        assert_eq!(
            (r.status, &r.body["fields"][0]["field"]),
            (422, &json!(field)),
            "{}",
            r.text
        );
    }
    assert_eq!(
        app.admin("DELETE", &format!("/api/v1/budgets/{id}"), None)
            .await
            .status,
        204
    );
    assert_eq!(
        app.admin("GET", &format!("/api/v1/budgets/{id}/status"), None)
            .await
            .status,
        404
    );
    assert_eq!(
        app.admin("DELETE", "/api/v1/budgets/not-a-uuid", None)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn config_version_bumps_on_env_change_only() {
    let app = app().await;
    app.provider_and_model().await;
    let v1 = app.settled_version().await;
    assert_eq!(app.put_env("data-team", &["mock-model"]).await.status, 200);
    // Long-poll past v1: the publisher renders in the background.
    assert!(
        app.version_after(v1)
            .await
            .expect("a new version within the poll")
            > v1
    );
    let v2 = app.settled_version().await;
    app.owners_key("data-team", "ci").await;
    assert_eq!(app.version_after(v2).await, None); // a key is not config
    assert_eq!(app.latest_version().await, v2);
}

#[tokio::test]
async fn long_poll_returns_204_when_unchanged() {
    let app = app().await;
    let latest = app.latest_version().await;
    let started = Instant::now();
    let r = app
        .call(
            "GET",
            &format!("/internal/gateway/config?after={latest}"),
            Some(GATEWAY),
            None,
        )
        .await;
    assert_eq!(r.status, 204);
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(900) && waited < Duration::from_secs(5),
        "{waited:?}"
    );
}

#[tokio::test]
async fn long_poll_wakes_when_config_changes() {
    let app = app().await;
    app.provider_and_model().await;
    let latest = app.settled_version().await;
    let url = format!("{}/internal/gateway/config?after={latest}", app.base);
    let http = app.http.clone();
    let poll = tokio::spawn(async move {
        let started = Instant::now();
        let resp = http.get(url).bearer_auth(GATEWAY).send().await.unwrap();
        (
            resp.status().as_u16(),
            resp.json::<Value>().await.ok(),
            started.elapsed(),
        )
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(app.put_env("data-team", &["mock-model"]).await.status, 200);
    let (status, body, waited) = poll.await.unwrap();
    assert_eq!(status, 200);
    assert!(
        waited < Duration::from_secs(1),
        "woke after {waited:?}, not at the 1 s timeout"
    );
    let body = body.unwrap();
    assert!(body["version"].as_i64().unwrap() > latest);
    let yaml = body["yaml"].as_str().unwrap();
    assert!(yaml.contains("id: data-team/mock-model"), "{yaml}");
    assert!(yaml.contains("key: mock-secret-key"));
    assert_eq!(sekisho_gateway::validate(yaml), Ok(()));
}

/// A waiting poll ends as soon as Sekisho starts shutting down, so a
/// graceful shutdown doesn't wait out the long poll (up to 30 s, past
/// Docker's 10 s stop timeout); polls that arrive while it drains answer at
/// once.
#[tokio::test]
async fn long_poll_ends_when_shutdown_begins() {
    let app = app().await;
    let latest = app.latest_version().await;
    let url = format!("{}/internal/gateway/config?after={latest}", app.base);
    let http = app.http.clone();
    let started = Instant::now();
    let poll = tokio::spawn(async move {
        let resp = http.get(url).bearer_auth(GATEWAY).send().await.unwrap();
        (resp.status().as_u16(), started.elapsed())
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    app.state.stop();
    let (status, waited) = poll.await.unwrap();
    assert_eq!(status, 204);
    assert!(
        waited < Duration::from_millis(700),
        "answered after {waited:?}, not when shutdown began"
    );
    let started = Instant::now();
    let r = app
        .call(
            "GET",
            &format!("/internal/gateway/config?after={latest}"),
            Some(GATEWAY),
            None,
        )
        .await;
    assert_eq!(r.status, 204);
    assert!(started.elapsed() < Duration::from_millis(500));
}

/// A change whose notification was lost (or whose publish failed) still
/// reaches the gateway: the publisher also re-renders on a timer.
#[tokio::test]
async fn missed_changes_are_published_by_the_timer() {
    let app = app().await;
    app.provider_and_model().await;
    let settled = app.settled_version().await;
    // Written straight to the database: no notification is sent. In one
    // transaction, or the timer could publish the environment without its model.
    let mut tx = app.store.pool().begin().await.unwrap();
    let env: uuid::Uuid =
        sqlx::query_scalar("insert into environments (name) values ('quiet-team') returning id")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    sqlx::query("insert into environment_models (environment_id, model_id, position) select $1, id, 0 from models where name = 'mock-model'")
        .bind(env)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let r = app
        .call(
            "GET",
            &format!("/internal/gateway/config?after={settled}"),
            Some(GATEWAY),
            None,
        )
        .await;
    assert_eq!(r.status, 200, "no new version within the long poll");
    assert!(
        r.body["yaml"]
            .as_str()
            .unwrap()
            .contains("id: quiet-team/mock-model")
    );
}

/// An agent that applied a version this database never had (it was
/// re-created, so versions started again) gets the newest config at once
/// instead of waiting for a version above its own.
#[tokio::test]
async fn an_agent_ahead_of_the_database_gets_the_newest() {
    let app = app().await;
    app.provider_and_model().await;
    let settled = app.settled_version().await;
    let started = Instant::now();
    let r = app
        .call(
            "GET",
            &format!("/internal/gateway/config?after={}", settled + 100),
            Some(GATEWAY),
            None,
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["version"], settled);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "it long-polled"
    );
}

const TENANT: &str = "11111111-2222-3333-4444-555555555555";
const CLIENT: &str = "66666666-7777-8888-9999-000000000000";

impl TestApp {
    async fn post_provider(&self, body: Value) -> Reply {
        self.admin("POST", "/api/v1/providers", Some(body)).await
    }

    async fn patch_provider(&self, name: &str, body: Value) -> Reply {
        self.admin("PATCH", &format!("/api/v1/providers/{name}"), Some(body))
            .await
    }
}

/// The answer's status and its first field error.
fn first_field(r: &Reply) -> (u16, &Value) {
    (r.status, &r.body["fields"][0]["field"])
}

#[tokio::test]
async fn bedrock_and_azure_providers_round_trip() {
    let app = app().await;
    let bedrock = app
        .post_provider(json!({
            "name": "bedrock-claude", "kind": "bedrock", "region": "us-east-1",
            "aws_access_key_id": "AKIAEXAMPLE0000001", "aws_secret_access_key": "aws-secret"
        }))
        .await;
    assert_eq!(bedrock.status, 201, "{}", bedrock.text);
    assert_eq!(
        (
            &bedrock.body["kind"],
            &bedrock.body["apis"],
            &bedrock.body["catalog_key"],
            &bedrock.body["credential"],
            &bedrock.body["region"],
            &bedrock.body["allow_private_network"],
            &bedrock.body["base_url"],
        ),
        (
            &json!("bedrock"),
            &Value::Null,
            &Value::Null,
            &json!("aws_access_keys"),
            &json!("us-east-1"),
            &json!(false),
            &Value::Null,
        )
    );
    assert!(bedrock.body.get("endpoint").is_none(), "{}", bedrock.text);

    let gpt = app
        .post_provider(json!({
            "name": "azure-gpt", "kind": "azure",
            "endpoint": "https://my-resource.openai.azure.com/", "cloud_identity": true
        }))
        .await;
    assert_eq!(gpt.status, 201, "{}", gpt.text);
    assert_eq!(
        (&gpt.body["credential"], &gpt.body["endpoint"],),
        (
            &json!("cloud_identity"),
            &json!("https://my-resource.openai.azure.com"), // canonical
        )
    );
    assert!(gpt.body.get("region").is_none(), "{}", gpt.text);

    let claude = app
        .post_provider(json!({
            "name": "azure-claude", "kind": "azure",
            "endpoint": "https://my-foundry.services.ai.azure.com/api/projects/team",
            "azure_tenant_id": TENANT, "azure_client_id": CLIENT, "azure_client_secret": "sp-secret"
        }))
        .await;
    assert_eq!(claude.status, 201, "{}", claude.text);
    assert_eq!(
        (&claude.body["credential"], &claude.body["endpoint"],),
        (
            &json!("azure_client_secret"),
            &json!("https://my-foundry.services.ai.azure.com/api/projects/team"),
        )
    );

    // Built-in kinds declare no APIs: agentgateway knows theirs.
    let anthropic = app
        .post_provider(json!({
            "name": "anthropic", "kind": "anthropic", "api_key": "sk-ant"
        }))
        .await;
    assert_eq!(anthropic.status, 201, "{}", anthropic.text);
    assert_eq!(
        (&anthropic.body["apis"], &anthropic.body["credential"]),
        (&Value::Null, &json!("key"))
    );

    let listed = app.admin("GET", "/api/v1/providers", None).await;
    assert_eq!(
        listed.body,
        json!([anthropic.body, claude.body, gpt.body, bedrock.body]), // sorted by name
        "{}",
        listed.text
    );
}

#[tokio::test]
async fn provider_credentials_are_validated() {
    let app = app().await;
    for (body, field) in [
        (json!({ "name": "a", "kind": "anthropic" }), "credential"),
        (
            json!({ "name": "a", "kind": "anthropic", "api_key": "k", "cloud_identity": true }),
            "credential",
        ),
        (
            json!({ "name": "b", "kind": "bedrock", "region": "us-east-1",
                    "api_key": "k", "aws_access_key_id": "AKIAEXAMPLE0000001", "aws_secret_access_key": "s" }),
            "credential",
        ),
        (
            json!({ "name": "b", "kind": "bedrock", "region": "us-east-1",
                    "aws_access_key_id": "AKIAEXAMPLE0000001" }),
            "aws_secret_access_key",
        ),
        (
            json!({ "name": "b", "kind": "bedrock", "region": "us-east-1",
                    "aws_session_token": "t" }),
            "aws_access_key_id",
        ),
        (
            json!({ "name": "a", "kind": "azure",
                    "endpoint": "https://r1.openai.azure.com", "azure_tenant_id": TENANT }),
            "azure_client_id",
        ),
        (
            json!({ "name": "a", "kind": "azure",
                    "endpoint": "https://evil.com/r1.openai.azure.com", "api_key": "k" }),
            "endpoint",
        ),
        (
            json!({ "name": "b", "kind": "bedrock", "api_key": "k" }),
            "region",
        ),
        (
            json!({ "name": "b", "kind": "bedrock", "region": "us-east-1",
                    "endpoint": "https://r1.openai.azure.com", "api_key": "k" }),
            "endpoint",
        ),
        (
            json!({ "name": "a", "kind": "anthropic", "region": "us-east-1", "api_key": "k" }),
            "region",
        ),
    ] {
        let r = app.post_provider(body.clone()).await;
        assert_eq!(first_field(&r), (422, &json!(field)), "{body}: {}", r.text);
    }

    // One answer lists every field error the request has.
    let r = app
        .post_provider(json!({ "name": "Bad_Name", "kind": "bedrock", "region": "us-east-1" }))
        .await;
    let fields: Vec<&Value> = r.body["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["field"])
        .collect();
    assert_eq!(
        (r.status, fields),
        (422, vec![&json!("name"), &json!("credential")]),
        "{}",
        r.text
    );
    assert_eq!(
        app.admin("GET", "/api/v1/providers", None).await.body,
        json!([])
    );
}

#[tokio::test]
async fn provider_secrets_never_returned() {
    let app = app().await;
    let aws = json!({
        "aws_access_key_id": "AKIAEXAMPLE0000002", "aws_secret_access_key": "s3cr3t-value",
        "aws_session_token": "t0ken-value"
    });
    let sp = json!({
        "azure_tenant_id": TENANT, "azure_client_id": CLIENT, "azure_client_secret": "sp-s3cr3t"
    });
    let with = |base: Value, extra: &Value| {
        let mut body = base;
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        body
    };
    let replies = [
        app.post_provider(with(
            json!({ "name": "bedrock", "kind": "bedrock", "region": "us-east-1" }),
            &aws,
        ))
        .await,
        app.patch_provider("bedrock", with(json!({ "region": "eu-west-1" }), &aws))
            .await,
        app.post_provider(with(
            json!({ "name": "azure", "kind": "azure",
                    "endpoint": "https://my-resource.openai.azure.com" }),
            &sp,
        ))
        .await,
        app.patch_provider(
            "azure",
            with(
                json!({ "endpoint": "https://other-resource.openai.azure.com" }),
                &sp,
            ),
        )
        .await,
        app.admin("GET", "/api/v1/providers", None).await,
    ];
    for r in &replies {
        assert!(r.status == 200 || r.status == 201, "{}", r.text);
        for secret in [
            "AKIAEXAMPLE0000002",
            "s3cr3t-value",
            "t0ken-value",
            "sp-s3cr3t",
            CLIENT,
            "api_key",
        ] {
            assert!(!r.text.contains(secret), "{secret} in {}", r.text);
        }
    }
    assert_eq!(replies[1].body["region"], "eu-west-1");
    assert_eq!(
        replies[3].body["endpoint"],
        "https://other-resource.openai.azure.com"
    );
}

#[tokio::test]
async fn moving_a_provider_needs_its_secret_again() {
    let app = app().await;
    app.provider_and_model().await;
    let r = app
        .patch_provider("mock", json!({ "base_url": "http://203.0.113.10/v1" }))
        .await;
    assert_eq!(first_field(&r), (422, &json!("credential")), "{}", r.text);
    let r = app
        .patch_provider(
            "mock",
            json!({ "base_url": "http://203.0.113.10/v1", "api_key": "moved-key" }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["base_url"], "http://203.0.113.10/v1");

    let created = app
        .post_provider(json!({
            "name": "bedrock", "kind": "bedrock", "region": "us-east-1",
            "aws_access_key_id": "AKIAEXAMPLE0000001", "aws_secret_access_key": "aws-secret"
        }))
        .await;
    assert_eq!(created.status, 201, "{}", created.text);
    let r = app
        .patch_provider("bedrock", json!({ "region": "eu-west-1" }))
        .await;
    assert_eq!(first_field(&r), (422, &json!("credential")), "{}", r.text);
    // Turning on private networks moves nothing.
    let r = app
        .patch_provider("bedrock", json!({ "allow_private_network": true }))
        .await;
    assert_eq!(
        (r.status, &r.body["allow_private_network"]),
        (200, &json!(true)),
        "{}",
        r.text
    );

    // The gateway's cloud identity only goes to AWS hosts.
    let r = app
        .post_provider(json!({
            "name": "bedrock-cloud", "kind": "bedrock", "region": "us-east-1",
            "cloud_identity": true, "base_url": "https://proxy.example.com"
        }))
        .await;
    assert_eq!(first_field(&r), (422, &json!("base_url")), "{}", r.text);

    // A provider's name and kind never change, and it has no format.
    for field in [
        json!({ "kind": "azure" }),
        json!({ "format": "openai" }),
        json!({ "name": "other" }),
    ] {
        let r = app.patch_provider("bedrock", field.clone()).await;
        assert_eq!(
            (r.status, &r.body["error"]),
            (400, &json!("bad_request")),
            "{field}: {}",
            r.text
        );
    }
}

/// A preset fills in a known host's kind, base URL, APIs and catalog key;
/// whatever the request gives wins.
#[tokio::test]
async fn a_preset_fills_in_the_host() {
    let app = app().await;
    // `allow_private_network` keeps the test off public DNS.
    let r = app
        .post_provider(json!({
            "name": "scw", "preset": "scaleway", "api_key": "k", "allow_private_network": true
        }))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(
        (
            &r.body["kind"],
            &r.body["base_url"],
            &r.body["apis"],
            &r.body["catalog_key"]
        ),
        (
            &json!("openai_compatible"),
            &json!("https://api.scaleway.ai/v1"),
            &json!([{ "api": "chat_completions", "path": null }]),
            &Value::Null,
        ),
        "{}",
        r.text
    );
    let r = app
        .post_provider(json!({
            "name": "ds", "preset": "deepseek", "api_key": "k", "allow_private_network": true
        }))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(
        (&r.body["apis"], &r.body["catalog_key"]),
        (
            &json!([
                { "api": "chat_completions", "path": null },
                { "api": "messages", "path": "/anthropic/v1/messages" },
                { "api": "responses", "path": null },
            ]),
            &json!("deepseek")
        )
    );
    // What the request gives wins over the preset.
    let r = app
        .post_provider(json!({
            "name": "ds-proxy", "preset": "deepseek", "base_url": "https://203.0.113.10/v1",
            "apis": [{ "api": "chat_completions" }], "catalog_key": "deepseek-eu", "api_key": "k"
        }))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(
        (&r.body["base_url"], &r.body["apis"], &r.body["catalog_key"]),
        (
            &json!("https://203.0.113.10/v1"),
            &json!([{ "api": "chat_completions", "path": null }]),
            &json!("deepseek-eu")
        )
    );
    for (body, field) in [
        (
            json!({ "name": "x", "preset": "nope", "api_key": "k" }),
            "preset",
        ),
        (
            json!({ "name": "x", "preset": "scaleway", "kind": "anthropic", "api_key": "k" }),
            "kind",
        ),
        (json!({ "name": "x", "api_key": "k" }), "kind"),
        // Ollama runs on the admin's own server.
        (
            json!({ "name": "x", "preset": "ollama", "api_key": "k" }),
            "base_url",
        ),
    ] {
        let r = app.post_provider(body.clone()).await;
        assert_eq!(first_field(&r), (422, &json!(field)), "{body}: {}", r.text);
        // An unknown preset is the only thing wrong, not a missing kind too.
        assert_eq!(r.body["fields"].as_array().unwrap().len(), 1, "{}", r.text);
    }
}

#[tokio::test]
async fn presets_are_listed() {
    let app = app().await;
    let r = app.admin("GET", "/api/v1/provider-presets", None).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let ids: Vec<&str> = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "baseten",
            "cerebras",
            "deepinfra",
            "deepseek",
            "fireworks",
            "groq",
            "huggingface",
            "mistral",
            "ollama",
            "openrouter",
            "scaleway",
            "togetherai"
        ]
    );
    assert_eq!(
        r.body[3],
        json!({
            "id": "deepseek", "name": "DeepSeek", "base_url": "https://api.deepseek.com/v1",
            "apis": [
                { "api": "chat_completions", "path": null },
                { "api": "messages", "path": "/anthropic/v1/messages" },
                { "api": "responses", "path": null },
            ],
            "catalog_key": "deepseek",
        })
    );
    assert_eq!(
        (&r.body[8]["id"], &r.body[8]["base_url"]),
        (&json!("ollama"), &Value::Null)
    );
    assert_eq!(
        (&r.body[10]["id"], &r.body[10]["catalog_key"]),
        (&json!("scaleway"), &Value::Null)
    );
    let (_, token) = app.sign_in("eve@example.com", &[]).await;
    assert_eq!(
        app.by(&token, "GET", "/api/v1/provider-presets", None)
            .await
            .status,
        403
    );
}

/// Providers lost their route format with plan 1d: one Bedrock or Azure
/// provider serves every tool.
#[tokio::test]
async fn format_is_no_longer_a_provider_field() {
    let app = app().await;
    let r = app
        .post_provider(json!({
            "name": "b", "kind": "bedrock", "format": "anthropic", "region": "us-east-1",
            "api_key": "k"
        }))
        .await;
    assert_eq!(
        (r.status, &r.body["error"]),
        (400, &json!("bad_request")),
        "{}",
        r.text
    );
    assert!(r.text.contains("format"), "{}", r.text);
    let r = app
        .post_provider(json!({
            "name": "b", "kind": "bedrock", "region": "us-east-1", "api_key": "k"
        }))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert!(r.body.get("format").is_none(), "{}", r.text);
}

/// A host's APIs and catalog key can be edited without its credential,
/// since they don't move the provider to another host; the config is
/// rendered again.
#[tokio::test]
async fn a_hosts_apis_can_be_edited() {
    let app = app().await;
    app.provider_and_model().await;
    assert_eq!(app.put_env("data-team", &["mock-model"]).await.status, 200);
    let settled = app.settled_version().await;
    let r = app
        .patch_provider(
            "mock",
            json!({
                "apis": [{ "api": "chat_completions" }, { "api": "responses", "path": "/v1/responses" }],
                "catalog_key": "mock-host"
            }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(
        (&r.body["apis"], &r.body["catalog_key"]),
        (
            &json!([
                { "api": "chat_completions", "path": null },
                { "api": "responses", "path": "/v1/responses" },
            ]),
            &json!("mock-host")
        )
    );
    let after = app
        .call(
            "GET",
            &format!("/internal/gateway/config?after={settled}"),
            Some(GATEWAY),
            None,
        )
        .await;
    assert_eq!(after.status, 200, "no new version after the edit");
    let yaml = after.body["yaml"].as_str().unwrap();
    assert!(
        yaml.contains("providerOverride: mock-host\n") && yaml.contains("path: /v1/responses\n"),
        "{yaml}"
    );

    for apis in [
        json!([]),
        json!([{ "api": "messages" }]),
        json!([{ "api": "chat" }]),
        json!([{ "api": "chat_completions", "path": "/../x" }]),
        json!([{ "api": "chat_completions" }, { "api": "chat_completions" }]),
    ] {
        let r = app.patch_provider("mock", json!({ "apis": apis })).await;
        assert_eq!(first_field(&r), (422, &json!("apis")), "{apis}: {}", r.text);
    }
    let r = app
        .patch_provider("mock", json!({ "catalog_key": null }))
        .await;
    assert_eq!(
        (r.status, &r.body["catalog_key"]),
        (200, &Value::Null),
        "{}",
        r.text
    );
}

#[tokio::test]
async fn private_addresses_need_the_setting() {
    let app = app().await;
    let compat = |name: &str, url: &str| json!({ "name": name, "kind": "openai_compatible", "base_url": url, "api_key": "k" });
    let r = app
        .post_provider(compat("local", "http://127.0.0.1:9/v1"))
        .await;
    assert_eq!(first_field(&r), (422, &json!("base_url")), "{}", r.text);
    assert!(
        r.body["fields"][0]["message"]
            .as_str()
            .unwrap()
            .contains("allow_private_network"),
        "{}",
        r.text
    );
    let mut allowed = compat("local", "http://127.0.0.1:9/v1");
    allowed["allow_private_network"] = json!(true);
    let r = app.post_provider(allowed).await;
    assert_eq!(
        (r.status, &r.body["allow_private_network"]),
        (201, &json!(true)),
        "{}",
        r.text
    );
    let mut metadata = compat("metadata", "http://169.254.169.254");
    metadata["allow_private_network"] = json!(true);
    let r = app.post_provider(metadata).await;
    assert_eq!(first_field(&r), (422, &json!("base_url")), "{}", r.text);

    // Turning the setting off checks the stored URL again.
    let r = app
        .patch_provider("local", json!({ "allow_private_network": false }))
        .await;
    assert_eq!(first_field(&r), (422, &json!("base_url")), "{}", r.text);
}

/// Switching a provider's credential to the gateway's cloud identity drops
/// its key from the next published config.
#[tokio::test]
async fn switching_to_cloud_identity_republishes_without_the_key() {
    let app = app().await;
    let r = app
        .post_provider(json!({
            "name": "bedrock", "kind": "bedrock", "region": "us-east-1",
            "api_key": "bedrock-key-123"
        }))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    let r = app
        .admin(
            "POST",
            "/api/v1/models",
            Some(json!({
                "name": "us.anthropic.claude-mock-v1:0", "provider": "bedrock",
                "input_price": "3", "output_price": "15"
            })),
        )
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(
        app.put_env("cloud", &["us.anthropic.claude-mock-v1:0"])
            .await
            .status,
        200
    );
    let settled = app.settled_version().await;
    let before = app
        .call("GET", "/internal/gateway/config", Some(GATEWAY), None)
        .await;
    assert!(
        before.body["yaml"]
            .as_str()
            .unwrap()
            .contains("bedrock-key-123")
    );

    let r = app
        .patch_provider("bedrock", json!({ "cloud_identity": true }))
        .await;
    assert_eq!(
        (r.status, &r.body["credential"]),
        (200, &json!("cloud_identity")),
        "{}",
        r.text
    );
    let after = app
        .call(
            "GET",
            &format!("/internal/gateway/config?after={settled}"),
            Some(GATEWAY),
            None,
        )
        .await;
    assert_eq!(after.status, 200, "no new version after the switch");
    assert!(
        !after.body["yaml"]
            .as_str()
            .unwrap()
            .contains("bedrock-key-123")
    );
}

#[tokio::test]
async fn model_cache_prices_round_trip() {
    let app = app().await;
    let r = app
        .post_provider(json!({ "name": "anthropic", "kind": "anthropic", "api_key": "k" }))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    let model = |body: Value| app.admin("POST", "/api/v1/models", Some(body));
    let r = model(json!({
        "name": "claude-x", "provider": "anthropic", "input_price": "3", "output_price": "15",
        "cache_read_price": "0.3", "cache_write_price": "3.75"
    }))
    .await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(
        (
            &r.body["input_price"],
            &r.body["output_price"],
            &r.body["cache_read_price"],
            &r.body["cache_write_price"]
        ),
        (&json!("3"), &json!("15"), &json!("0.3"), &json!("3.75"))
    );
    let created = r.body.clone();
    let r = model(json!({ "name": "claude-y", "provider": "anthropic" })).await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(
        (&r.body["cache_read_price"], &r.body["cache_write_price"]),
        (&Value::Null, &Value::Null)
    );
    let listed = app.admin("GET", "/api/v1/models", None).await;
    assert_eq!(listed.body, json!([created, r.body]), "{}", listed.text);

    let r = model(json!({
        "name": "claude-z", "provider": "anthropic", "cache_read_price": "0.3"
    }))
    .await;
    assert_eq!(
        (r.status, &r.body["fields"][0]["field"]),
        (422, &json!("cache_read_price")),
        "{}",
        r.text
    );
    let r = model(json!({
        "name": "claude-z", "provider": "anthropic", "input_price": "3", "output_price": "15",
        "cache_write_price": "lots"
    }))
    .await;
    assert_eq!(
        (r.status, &r.body["fields"][0]["field"]),
        (422, &json!("cache_write_price")),
        "{}",
        r.text
    );
}

// ------------------------------------------------------------ environments in YAML, owners (plan 3, Task 8)

/// A call with a raw body: status, `Content-Type` and text.
async fn raw(
    app: &TestApp,
    method: &str,
    path: &str,
    content_type: Option<&str>,
    accept: Option<&str>,
    body: Option<&str>,
) -> (u16, String, String) {
    let mut req = app
        .http
        .request(method.parse().unwrap(), format!("{}{path}", app.base))
        .bearer_auth(&app.token);
    if let Some(ct) = content_type {
        req = req.header("content-type", ct);
    }
    if let Some(a) = accept {
        req = req.header("accept", a);
    }
    if let Some(b) = body {
        req = req.body(b.to_owned());
    }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    let ct = resp
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_owned())
        .unwrap_or_default();
    (status, ct, resp.text().await.unwrap())
}

const TEAM_YAML: &str = "api_version: sekisho/v1alpha1
kind: Environment
name: team
description: The team.
access_groups:
- github/eng
models:
- mock-model
default_models:
  anthropic: mock-model
small_model: mock-model
labels:
  cost-centre: 4711
";

#[tokio::test]
async fn an_environment_round_trips_as_yaml() {
    let app = app().await;
    app.provider_and_model().await;
    let path = "/api/v1/environments/team";
    let (status, ct, text) = raw(
        &app,
        "PUT",
        path,
        Some("application/yaml"),
        None,
        Some(TEAM_YAML),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    assert!(ct.starts_with("application/json"), "{ct}");
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["labels"], json!({"cost-centre": "4711"}));
    assert_eq!(body["default_models"]["anthropic"], "mock-model");
    assert_eq!(body["small_model"], "mock-model");
    assert_eq!(body["owner"], json!(app.owner));

    let (status, ct, yaml) = raw(&app, "GET", path, None, Some("application/yaml"), None).await;
    assert_eq!(status, 200, "{yaml}");
    assert_eq!(ct, "application/yaml");
    assert!(yaml.contains("cost-centre: '4711'"), "{yaml}");
    assert!(!yaml.contains("owner"), "{yaml}");
    // What GET writes, PUT reads back to the same document.
    let (status, _, text) = raw(
        &app,
        "PUT",
        path,
        Some("application/yaml"),
        None,
        Some(&yaml),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let (_, _, again) = raw(&app, "GET", path, None, Some("application/yaml"), None).await;
    assert_eq!(again, yaml);
    // A PUT in YAML may ask for YAML back.
    let (_, ct, _) = raw(
        &app,
        "PUT",
        path,
        Some("application/yaml"),
        Some("application/yaml"),
        Some(&yaml),
    )
    .await;
    assert_eq!(ct, "application/yaml");

    // The JSON answer goes back as it is.
    let got = app.admin("GET", path, None).await;
    let put = app.admin("PUT", path, Some(got.body.clone())).await;
    assert_eq!(put.status, 200, "{}", put.text);
    let mut before = got.body.clone();
    let mut after = app.admin("GET", path, None).await.body;
    before["updated_at"] = Value::Null;
    after["updated_at"] = Value::Null;
    assert_eq!(before, after);
    assert_eq!(
        after["effective_default_models"],
        json!({"anthropic": "mock-model", "openai": "mock-model", "gemini": null, "small": "mock-model"})
    );
    assert_eq!(after["catalog_status"], json!([]));
    assert_eq!(after["delivered"], json!([]));

    // YAML whose name isn't the path's.
    let other = TEAM_YAML.replace("name: team", "name: other");
    let (status, _, text) = raw(
        &app,
        "PUT",
        path,
        Some("application/yaml"),
        None,
        Some(&other),
    )
    .await;
    assert_eq!(status, 422, "{text}");
    assert!(text.contains("\"name\""), "{text}");
    // YAML must say what it is.
    let bare = TEAM_YAML.replace("api_version: sekisho/v1alpha1\nkind: Environment\n", "");
    let (status, _, text) = raw(
        &app,
        "PUT",
        path,
        Some("application/yaml"),
        None,
        Some(&bare),
    )
    .await;
    assert_eq!(status, 422, "{text}");
    assert!(
        text.contains("api_version") && text.contains("\"kind\""),
        "{text}"
    );
    let (status, _, _) = raw(
        &app,
        "PUT",
        path,
        Some("application/yaml"),
        None,
        Some("a: ["),
    )
    .await;
    assert_eq!(status, 422);
}

#[tokio::test]
async fn yaml_with_an_owner_is_refused() {
    let app = app().await;
    app.provider_and_model().await;
    let yaml = format!("{TEAM_YAML}owner: {}\n", app.owner);
    let (status, _, text) = raw(
        &app,
        "PUT",
        "/api/v1/environments/team",
        Some("application/yaml"),
        None,
        Some(&yaml),
    )
    .await;
    assert_eq!(status, 422, "{text}");
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["fields"][0]["field"], "owner", "{text}");
    // JSON may still name the owner; a bad one is a bad request.
    let bad = app
        .admin(
            "PUT",
            "/api/v1/environments/team",
            Some(json!({"models": ["mock-model"], "owner": "nobody"})),
        )
        .await;
    assert_eq!(bad.status, 400, "{}", bad.text);
}

#[tokio::test]
async fn the_owner_changes_with_patch() {
    let app = app().await;
    app.provider_and_model().await;
    assert_eq!(app.put_env("team", &["mock-model"]).await.status, 200);
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let path = "/api/v1/environments/team";

    let r = app.admin("PATCH", path, Some(json!({"owner": ada}))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["owner"], json!(ada));
    assert_eq!(r.body["owner_email"], "ada@example.com");
    assert_eq!(r.body["models"], json!(["mock-model"]));

    let r = app.admin("PATCH", path, Some(json!({}))).await;
    assert_eq!(r.status, 422, "{}", r.text);
    assert_eq!(r.body["fields"][0]["field"], "owner");
    let r = app
        .admin("PATCH", path, Some(json!({"owner": ada, "models": []})))
        .await;
    assert_eq!(r.status, 400, "{}", r.text);
    let r = app
        .admin("PATCH", path, Some(json!({"owner": Uuid::nil()})))
        .await;
    assert_eq!(r.status, 422, "{}", r.text);
    let r = app
        .admin(
            "PATCH",
            "/api/v1/environments/nope",
            Some(json!({"owner": ada})),
        )
        .await;
    assert_eq!(r.status, 404, "{}", r.text);
}

#[tokio::test]
async fn environments_made_before_plan_3_still_load() {
    let app = app().await;
    sqlx::query(
        "insert into environments (name, description, notice, access_groups, owner_id) \
         values ('old', 'From before.', '', '{github/eng}', $1)",
    )
    .bind(app.owner)
    .execute(app.store.pool())
    .await
    .unwrap();
    let r = app.admin("GET", "/api/v1/environments/old", None).await;
    assert_eq!(r.status, 200, "{}", r.text);
    for list in [
        "models",
        "mcp_servers",
        "a2a_agents",
        "skills",
        "plugins",
        "prompts",
        "toolkits",
        "catalog_status",
        "delivered",
    ] {
        assert_eq!(r.body[list], json!([]), "{list}");
    }
    assert_eq!(
        r.body["default_models"],
        json!({"anthropic": null, "openai": null, "gemini": null})
    );
    assert_eq!(r.body["small_model"], Value::Null);
    assert_eq!(r.body["labels"], json!({}));
    assert_eq!(
        r.body["effective_default_models"],
        json!({"anthropic": null, "openai": null, "gemini": null, "small": null})
    );
    let all = app.admin("GET", "/api/v1/environments", None).await;
    assert_eq!(all.body[0]["name"], "old");
}

#[tokio::test]
async fn a_token_bound_to_an_mcp_endpoint_is_no_api_token() {
    let app = app().await;
    let aud = format!("{ISSUER}/env/pay/mcp");
    // `app.token` is an admin's.
    let bound = sekisho_testkit::people::rebound(&app.store, &app.sb, &app.token, &aud).await;
    for path in ["/api/v1/me", "/api/v1/users"] {
        let ok = app.call("GET", path, Some(&app.token), None).await;
        assert_eq!(ok.status, 200, "{path}");
        let refused = app.call("GET", path, Some(&bound), None).await;
        assert_eq!(refused.status, 401, "{path}");
    }
}

#[tokio::test]
async fn admins_read_and_replace_the_mcp_settings() {
    let app = common::app().await;
    let path = "/api/v1/mcp-settings";
    let defaults = json!({
        "allowed_redirect_hosts": [],
        "metadata_document_hosts": null,
        "dynamic_registration": true,
    });
    let r = app.admin("GET", path, None).await;
    assert_eq!((r.status, &r.body), (200, &defaults), "{}", r.text);
    let changed = json!({
        "allowed_redirect_hosts": ["IDE.example.com"],
        "metadata_document_hosts": ["clients.example.com"],
        "dynamic_registration": false,
    });
    let r = app.admin("PUT", path, Some(changed)).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["allowed_redirect_hosts"], json!(["ide.example.com"]));
    assert_eq!(app.admin("GET", path, None).await.body, r.body);
    for (field, host) in [
        ("allowed_redirect_hosts", "https://ide.example.com"),
        ("allowed_redirect_hosts", "ide.example.com:443"),
        ("metadata_document_hosts", "a.example/doc"),
        ("metadata_document_hosts", ""),
    ] {
        let mut body = defaults.clone();
        body[field] = json!([host]);
        let r = app.admin("PUT", path, Some(body)).await;
        assert_eq!(r.status, 422, "{host}: {}", r.text);
        assert!(r.text.contains(field), "{}", r.text);
    }
    let (_, developer) = app.sign_in("dev@example.com", &["eng"]).await;
    assert_eq!(app.by(&developer, "GET", path, None).await.status, 403);
    assert_eq!(app.call("GET", path, None, None).await.status, 401);
}

#[tokio::test]
async fn admins_read_and_replace_the_sign_in_settings() {
    let app = common::app().await;
    let path = "/api/v1/sign-in-settings";
    let hours = |n: i64| json!({ "session_lifetime_hours": n });
    let r = app.admin("GET", path, None).await;
    assert_eq!((r.status, &r.body), (200, &hours(168)), "{}", r.text);
    for n in [1, 720] {
        let r = app.admin("PUT", path, Some(hours(n))).await;
        assert_eq!((r.status, &r.body), (200, &hours(n)), "{}", r.text);
        assert_eq!(app.admin("GET", path, None).await.body, hours(n));
    }
    for n in [0, 721, -1] {
        let r = app.admin("PUT", path, Some(hours(n))).await;
        assert_eq!(r.status, 422, "{n}: {}", r.text);
        assert_eq!(r.body["fields"][0]["field"], "session_lifetime_hours");
    }
    for body in [
        json!({}),
        json!({ "session_lifetime_hours": null }),
        json!({ "session_lifetime_hours": 1.5 }),
        json!({ "session_lifetime_hours": "24" }),
        json!({ "session_lifetime_hours": 24, "session_idle_hours": 1 }),
    ] {
        let r = app.admin("PUT", path, Some(body.clone())).await;
        assert_eq!(
            (r.status, &r.body["error"]),
            (400, &json!("bad_request")),
            "{body}: {}",
            r.text
        );
    }
    assert_eq!(app.admin("GET", path, None).await.body, hours(720));

    let (_, developer) = app.sign_in("dev@example.com", &["eng"]).await;
    for (method, body) in [("GET", None), ("PUT", Some(hours(24)))] {
        let r = app.by(&developer, method, path, body.clone()).await;
        assert_eq!(r.status, 403, "{method}: {}", r.text);
        let r = app.call(method, path, None, body).await;
        assert_eq!(r.status, 401, "{method}: {}", r.text);
    }

    // Who changed it, and from what.
    let rows = app.events("setting.changed").await;
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert_eq!(rows[0].actor_id, Some(app.owner));
    assert_eq!(rows[0].credential_kind.as_deref(), Some("session"));
    let states = (&rows[0].before, &rows[0].after);
    assert_eq!(states, (&Some(hours(168)), &Some(hours(1))));
}

#[tokio::test]
async fn admins_read_and_replace_how_long_keys_last() {
    let app = common::app().await;
    let path = "/api/v1/key-settings";
    let limit = |days: Option<i64>| json!({ "max_life_days": days });
    let r = app.admin("GET", path, None).await;
    assert_eq!((r.status, &r.body), (200, &limit(Some(365))), "{}", r.text);

    // No end is an answer only once an admin lifts the limit.
    let key = |name: &str| json!({ "environment": "team", "name": name });
    assert_eq!(app.put_env("team", &[]).await.status, 200);
    let r = app.admin("POST", "/api/v1/me/keys", Some(key("a"))).await;
    assert_eq!(r.status, 422, "{}", r.text);
    assert_eq!(r.body["fields"][0]["field"], "expires_at", "{}", r.text);
    assert!(r.text.contains("365 days"), "{}", r.text);
    let r = app.admin("PUT", path, Some(limit(None))).await;
    let lifted = json!({ "max_life_days": null, "keys_shortened": 0 });
    assert_eq!((r.status, &r.body), (200, &lifted), "{}", r.text);
    assert_eq!(app.admin("GET", path, None).await.body, limit(None));
    let r = app.admin("POST", "/api/v1/me/keys", Some(key("a"))).await;
    assert_eq!(r.status, 201, "{}", r.text);

    let r = app.admin("PUT", path, Some(limit(Some(30)))).await;
    let set = json!({ "max_life_days": 30, "keys_shortened": 1 });
    assert_eq!((r.status, &r.body), (200, &set), "{}", r.text);
    let keys = app.admin("GET", "/api/v1/me/keys", None).await;
    assert!(keys.body[0]["expires_at"].is_string(), "{}", keys.text);

    for days in [0, 366, -1] {
        let r = app.admin("PUT", path, Some(limit(Some(days)))).await;
        assert_eq!(r.status, 422, "{days}: {}", r.text);
        assert_eq!(r.body["fields"][0]["field"], "max_life_days");
    }
    // A forgotten field must not lift the limit.
    for body in [
        json!({}),
        json!({ "max_life_days": 1.5 }),
        json!({ "max_life_days": "30" }),
        json!({ "max_life_days": 30, "idle_days": 1 }),
    ] {
        let r = app.admin("PUT", path, Some(body.clone())).await;
        assert_eq!(
            (r.status, &r.body["error"]),
            (400, &json!("bad_request")),
            "{body}: {}",
            r.text
        );
    }
    assert_eq!(app.admin("GET", path, None).await.body, limit(Some(30)));
    assert_only_for_admins(&app, path, limit(Some(10))).await;

    let rows = app.events("setting.changed").await;
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert_eq!(rows[1].actor_id, Some(app.owner));
    let states = (&rows[1].before, &rows[1].after);
    assert_eq!(states, (&Some(limit(None)), &Some(limit(Some(30)))));
}

/// `path` is only for admins, to read as to change.
async fn assert_only_for_admins(app: &TestApp, path: &str, body: Value) {
    let (_, developer) = app.sign_in("dev@example.com", &["eng"]).await;
    for (method, body) in [("GET", None), ("PUT", Some(body))] {
        let r = app.by(&developer, method, path, body.clone()).await;
        assert_eq!(r.status, 403, "{method}: {}", r.text);
        let r = app.call(method, path, None, body).await;
        assert_eq!(r.status, 401, "{method}: {}", r.text);
    }
}

async fn assert_bad_requests(app: &TestApp, path: &str, bodies: &[Value]) {
    for body in bodies {
        let r = app.admin("PUT", path, Some(body.clone())).await;
        assert_eq!(
            (r.status, &r.body["error"]),
            (400, &json!("bad_request")),
            "{body}: {}",
            r.text
        );
    }
}

/// `body` is refused with 422 on `field` alone.
async fn assert_field_refused(app: &TestApp, path: &str, body: Value, field: &str) {
    let r = app.admin("PUT", path, Some(body.clone())).await;
    assert_eq!(r.status, 422, "{body}: {}", r.text);
    assert_eq!(r.body["fields"].as_array().unwrap().len(), 1, "{}", r.text);
    assert_eq!(r.body["fields"][0]["field"], field, "{body}");
}

#[tokio::test]
async fn admins_read_and_replace_the_log_level() {
    let app = common::app().await;
    let path = "/api/v1/log-level";
    let level = |level: Option<&str>| json!({ "log_level": level });
    let r = app.admin("GET", path, None).await;
    assert_eq!((r.status, &r.body), (200, &level(None)), "{}", r.text);
    for word in ["error", "warn", "info", "debug"] {
        let r = app.admin("PUT", path, Some(level(Some(word)))).await;
        assert_eq!((r.status, &r.body), (200, &level(Some(word))), "{}", r.text);
        assert_eq!(app.admin("GET", path, None).await.body, level(Some(word)));
    }
    for word in ["inof", "off", "trace", "", "sekisho=debug", "DEBUG"] {
        assert_field_refused(&app, path, level(Some(word)), "log_level").await;
    }
    let bad = [
        json!({}),
        json!({ "log_level": 1 }),
        json!({ "log_level": "info", "for_minutes": 5 }),
    ];
    assert_bad_requests(&app, path, &bad).await;
    assert_eq!(
        app.admin("GET", path, None).await.body,
        level(Some("debug"))
    );
    let r = app.admin("PUT", path, Some(level(None))).await;
    assert_eq!((r.status, &r.body), (200, &level(None)), "{}", r.text);
    assert_eq!(app.admin("GET", path, None).await.body, level(None));
    assert_only_for_admins(&app, path, level(Some("info"))).await;

    let rows = app.events("audit.log_level_changed").await;
    assert_eq!(rows.len(), 5, "{rows:#?}");
    assert_eq!(rows[0].actor_id, Some(app.owner));
    let states = (&rows[0].before, &rows[0].after);
    assert_eq!(states, (&Some(level(None)), &Some(level(Some("error")))));
}

#[tokio::test]
async fn admins_read_and_replace_the_audit_retention() {
    let app = common::app().await;
    let path = "/api/v1/audit-retention";
    let days = |security: i64, usage: i64, spend: i64| json!({ "security_days": security, "usage_days": usage, "spend_days": spend });
    let r = app.admin("GET", path, None).await;
    assert_eq!(
        (r.status, &r.body),
        (200, &days(365, 90, 400)),
        "{}",
        r.text
    );
    for body in [days(90, 30, 90), days(3650, 730, 3650)] {
        let r = app.admin("PUT", path, Some(body.clone())).await;
        assert_eq!((r.status, &r.body), (200, &body), "{}", r.text);
        assert_eq!(app.admin("GET", path, None).await.body, body);
    }
    for (body, field) in [
        (days(89, 90, 400), "security_days"),
        (days(3651, 90, 400), "security_days"),
        (days(365, 29, 400), "usage_days"),
        (days(365, 731, 400), "usage_days"),
        (days(365, 90, 89), "spend_days"),
        (days(365, 90, 3651), "spend_days"),
    ] {
        assert_field_refused(&app, path, body, field).await;
    }
    let mut unknown = days(365, 90, 400);
    unknown["traces_days"] = json!(14);
    let bad = [
        json!({}),
        json!({ "security_days": 365, "usage_days": 90 }),
        json!({ "security_days": 365, "usage_days": 90, "spend_days": null }),
        json!({ "security_days": 365, "usage_days": 90.5, "spend_days": 400 }),
        json!({ "security_days": "365", "usage_days": 90, "spend_days": 400 }),
        unknown,
    ];
    assert_bad_requests(&app, path, &bad).await;
    let last = days(3650, 730, 3650);
    assert_eq!(app.admin("GET", path, None).await.body, last);
    assert_only_for_admins(&app, path, days(365, 90, 400)).await;

    let rows = app.events("audit.retention_changed").await;
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert_eq!(rows[0].actor_id, Some(app.owner));
    assert_eq!(rows[0].before, Some(days(365, 90, 400)));
    assert_eq!(rows[1].after, Some(last));
}

#[tokio::test]
async fn admins_read_and_replace_the_legal_hold() {
    let app = common::app().await;
    let path = "/api/v1/legal-hold";
    let off = json!({ "on": false, "reason": null, "since": null });
    let r = app.admin("GET", path, None).await;
    assert_eq!((r.status, &r.body), (200, &off), "{}", r.text);

    let on = |reason: &str| json!({ "on": true, "reason": reason });
    let r = app.admin("PUT", path, Some(on(" case 12 "))).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["reason"], "case 12");
    let since = r.body["since"].clone();
    assert!(since.is_string(), "{}", r.text);
    assert_eq!(app.admin("GET", path, None).await.body, r.body);
    // Another reason, the same hold.
    let r = app.admin("PUT", path, Some(on("case 13"))).await;
    let held = json!({ "on": true, "reason": "case 13", "since": since });
    assert_eq!((r.status, &r.body), (200, &held), "{}", r.text);

    // Another setting saved meanwhile leaves the hold on.
    let level = json!({ "log_level": "warn" });
    let r = app.admin("PUT", "/api/v1/log-level", Some(level)).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(app.admin("GET", path, None).await.body, held);

    let long = "x".repeat(501);
    for body in [
        json!({ "on": true }),
        json!({ "on": true, "reason": null }),
        on(""),
        on("   "),
        on(&long),
        on("two\nlines"),
        json!({ "on": false, "reason": "case 13" }),
    ] {
        assert_field_refused(&app, path, body, "reason").await;
    }
    let bad = [
        json!({}),
        json!({ "reason": "case 13" }),
        json!({ "on": null, "reason": "case 13" }),
        json!({ "on": "true", "reason": "case 13" }),
        json!({ "on": true, "reason": 13 }),
        held.clone(),
    ];
    assert_bad_requests(&app, path, &bad).await;
    assert_eq!(app.admin("GET", path, None).await.body, held);
    assert_only_for_admins(&app, path, json!({ "on": false })).await;

    let r = app.admin("PUT", path, Some(json!({ "on": false }))).await;
    assert_eq!((r.status, &r.body), (200, &off), "{}", r.text);
    assert_eq!(app.admin("GET", path, None).await.body, off);

    let rows = app.events("audit.legal_hold_changed").await;
    assert_eq!(rows.len(), 3, "{rows:#?}");
    assert_eq!(rows[0].actor_id, Some(app.owner));
    assert_eq!(rows[0].before, Some(off.clone()));
    assert_eq!((&rows[2].before, &rows[2].after), (&Some(held), &Some(off)));
}

#[tokio::test]
async fn old_records_go_by_themselves() {
    let app = common::app().await;
    let store = (*app.store).clone();
    let month = time::macros::datetime!(2024-02-10 12:00 UTC);
    store.ensure_partition_for(month).await.unwrap();
    let is_there = async || {
        let sql = "select to_regclass('audit_events_y2024m02') is not null";
        let there: bool = sqlx::query_scalar(sql)
            .fetch_one(app.store.pool())
            .await
            .unwrap();
        there
    };
    // Not as the server starts: an admin may have a hold to turn on first.
    let hourly = start_retention(store.clone(), RETENTION_EVERY);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(is_there().await);
    hourly.abort();

    let often = start_retention(store, Duration::from_millis(50));
    let started = Instant::now();
    while is_there().await {
        assert!(started.elapsed() < Duration::from_secs(10), "still there");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    often.abort();
}

#[tokio::test]
async fn registration_is_limited_by_the_address_a_trusted_proxy_names() {
    let app = common::app_from(sekisho_server::app::Settings {
        trusted_proxies: vec!["127.0.0.1/32".parse().unwrap()],
        ..common::settings()
    })
    .await;
    let register = |from: &'static str| {
        app.http
            .post(format!("{}/oauth/register", app.base))
            .header("x-forwarded-for", from)
            .json(&json!({ "redirect_uris": ["http://localhost/cb"] }))
            .send()
    };
    for i in 0..80 {
        assert_eq!(register("203.0.113.1").await.unwrap().status(), 201, "{i}");
    }
    assert_eq!(register("203.0.113.1").await.unwrap().status(), 429);
    assert_eq!(register("203.0.113.2").await.unwrap().status(), 201);
}
