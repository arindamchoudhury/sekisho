//! Webhooks, against the stack in `e2e/docker-compose.yml`: both of its
//! Sekishos look for due deliveries every second, and the mock is the
//! receiver.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::StatusCode;
use sekisho_core::mac::hmac_sha256;
use sekisho_e2e::*;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

/// An endpoint whose receiver answers `answer`: its path in the API, its
/// secret, and the name under which the mock keeps what it gets.
async fn endpoint(answer: &str) -> (String, String, String) {
    let test = unique("webhook");
    let (status, body) = admin(
        "POST",
        "/api/v1/webhooks",
        Some(json!({
            "name": test,
            "url": format!("{MOCK_INTERNAL}/_webhooks/{answer}/{test}"),
            "format": "standard",
            "allow_private_network": true,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let path = format!("/api/v1/webhooks/{}", body["id"].as_str().unwrap());
    let secret = body["secret"].as_str().unwrap().to_owned();
    (path, secret, test)
}

async fn send_test(endpoint: &str) {
    let (status, body) = admin("POST", &format!("{endpoint}/test"), None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
}

async fn received(test: &str) -> Vec<Value> {
    let answer = http().get(format!("{MOCK}/_webhooks/{test}")).send().await;
    answer.unwrap().json().await.unwrap()
}

/// The endpoint's only delivery, once it has ended.
async fn ended(endpoint: &str, within: Duration) -> Value {
    let started = Instant::now();
    loop {
        let (status, body) = admin("GET", &format!("{endpoint}/deliveries"), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let deliveries = body.as_array().unwrap();
        assert_eq!(deliveries.len(), 1, "{body}");
        if deliveries[0]["state"] != "pending" {
            return deliveries[0].clone();
        }
        assert!(started.elapsed() < within, "it hasn't ended: {body}");
        sleep(Duration::from_millis(500)).await;
    }
}

/// Each signature is made again over the raw body, as a receiver does.
fn assert_signed(request: &Value, secret: &str) {
    let of = |name: &str| request["headers"][name].as_str().unwrap();
    let raw = STANDARD.decode(request["body"].as_str().unwrap()).unwrap();
    let key = STANDARD
        .decode(secret.strip_prefix("whsec_").unwrap())
        .unwrap();
    let head = format!("{}.{}.", of("webhook-id"), of("webhook-timestamp"));
    let signed = [head.as_bytes(), &raw].concat();
    let expected = format!("v1,{}", STANDARD.encode(hmac_sha256(&key, &signed)));
    assert_eq!(of("webhook-signature"), expected);
}

#[tokio::test]
#[ignore]
async fn a_signed_test_event_arrives_once() {
    let (endpoint, secret, test) = endpoint("200").await;
    send_test(&endpoint).await;
    let delivery = ended(&endpoint, Duration::from_secs(20)).await;
    assert_eq!(delivery["state"], "delivered", "{delivery}");
    let got = received(&test).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_signed(&got[0], &secret);
    assert_eq!(got[0]["headers"]["webhook-id"], delivery["webhook_id"]);
    assert_eq!(got[0]["headers"]["content-type"], "application/json");
    let raw = STANDARD.decode(got[0]["body"].as_str().unwrap()).unwrap();
    let body: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(body["type"], "webhook.test");
    assert_eq!(body["timestamp"], delivery["occurred_at"]);
    // Neither Sekisho sends it again.
    sleep(Duration::from_secs(10)).await;
    assert_eq!(received(&test).await.len(), 1);
}

#[tokio::test]
#[ignore]
async fn a_failed_delivery_is_tried_again() {
    let (endpoint, secret, test) = endpoint("500-then-200").await;
    send_test(&endpoint).await;
    // The second attempt comes about 5 s after the first.
    let delivery = ended(&endpoint, Duration::from_secs(30)).await;
    assert_eq!(delivery["state"], "delivered", "{delivery}");
    assert_eq!(delivery["attempts"], 2);
    let statuses: Vec<_> = delivery["log"]
        .as_array()
        .unwrap()
        .iter()
        .map(|attempt| attempt["status"].as_i64())
        .collect();
    assert_eq!(statuses, [Some(500), Some(200)], "{delivery}");
    let got = received(&test).await;
    assert_eq!(got.len(), 2, "{got:?}");
    for request in &got {
        assert_eq!(request["headers"]["webhook-id"], delivery["webhook_id"]);
        assert_signed(request, &secret);
    }
    assert_eq!(got[0]["body"], got[1]["body"]);
}
