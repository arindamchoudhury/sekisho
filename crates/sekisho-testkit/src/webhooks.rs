//! Receivers of Sekisho's webhooks. `POST /_webhooks/{answer}/{test}` keeps
//! the request's headers and raw body for `test` and answers as `{answer}`
//! says; `GET /_webhooks/{test}` lists what `test` got, oldest first.
//!
//! `{answer}` is one of:
//! - `200`, `204`, `410`, `500`: that status;
//! - `302`: a redirect to `200` of the same test;
//! - `429`: with a `Retry-After` of the query's `retry_after`, if it has one;
//! - `500-then-200`: 500 for the test's first request and 200 after it;
//! - `hangs`: nothing, for as long as the sender waits;
//! - `endless`: 200, and a body that never ends.
//!
//! An answer with a body has [`ANSWER`] in it, which Sekisho must not keep.

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tokio_stream::StreamExt as _;

/// What the answers' bodies say.
pub const ANSWER: &str = "webhook-answer-marker";

/// What each test got.
type Received = Arc<Mutex<HashMap<String, Vec<Value>>>>;

pub fn router() -> Router {
    Router::new()
        .route("/_webhooks/{answer}/{test}", post(receive))
        .route("/_webhooks/{test}", get(list))
        .with_state(Received::default())
}

/// `[{"answer", "headers", "body"}]`: the body in base64, since a signature is
/// over its bytes.
async fn list(State(received): State<Received>, Path(test): Path<String>) -> Json<Vec<Value>> {
    let received = received.lock().unwrap_or_else(PoisonError::into_inner);
    Json(received.get(&test).cloned().unwrap_or_default())
}

async fn receive(
    State(received): State<Received>,
    Path((answer, test)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let before = {
        let headers: BTreeMap<&str, String> = headers
            .iter()
            .map(|(name, value)| {
                let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
                (name.as_str(), value)
            })
            .collect();
        let mut received = received.lock().unwrap_or_else(PoisonError::into_inner);
        let own = received.entry(test.clone()).or_default();
        own.push(json!({
            "answer": answer,
            "headers": headers,
            "body": STANDARD.encode(&body),
        }));
        own.len() - 1
    };
    match answer.as_str() {
        "200" => ANSWER.into_response(),
        "204" => StatusCode::NO_CONTENT.into_response(),
        "302" => {
            let to = format!("/_webhooks/200/{test}");
            (StatusCode::FOUND, [(header::LOCATION, to)], ANSWER).into_response()
        }
        "410" => (StatusCode::GONE, ANSWER).into_response(),
        "500" => (StatusCode::INTERNAL_SERVER_ERROR, ANSWER).into_response(),
        "500-then-200" if before == 0 => {
            (StatusCode::INTERNAL_SERVER_ERROR, ANSWER).into_response()
        }
        "500-then-200" => ANSWER.into_response(),
        "429" => {
            let mut response = (StatusCode::TOO_MANY_REQUESTS, ANSWER).into_response();
            if let Some(wait) = query.get("retry_after").and_then(|v| v.parse().ok()) {
                response.headers_mut().insert(header::RETRY_AFTER, wait);
            }
            response
        }
        "hangs" => std::future::pending().await,
        "endless" => {
            let start =
                tokio_stream::once(Ok::<_, Infallible>(Bytes::from_static(ANSWER.as_bytes())));
            Body::from_stream(start.chain(tokio_stream::pending())).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn each_answer_is_as_asked() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/_webhooks", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router()).await.unwrap() });
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_millis(300))
            .build()
            .unwrap();
        let send = async |path: &str| {
            let request = http.post(format!("{base}/{path}")).body("raw \u{e9}");
            request.header("webhook-id", "m1").send().await
        };
        for (path, status) in [
            ("200/a", 200),
            ("204/a", 204),
            ("302/a", 302),
            ("410/a", 410),
            ("500/a", 500),
            ("429/a?retry_after=7", 429),
            ("500-then-200/b", 500),
            ("500-then-200/b", 200),
            ("endless/c", 200),
        ] {
            let answer = send(path).await.unwrap();
            assert_eq!(answer.status().as_u16(), status, "{path}");
            match status {
                302 => assert_eq!(answer.headers()["location"], "/_webhooks/200/a"),
                429 => assert_eq!(answer.headers()["retry-after"], "7"),
                _ => {}
            }
        }
        assert!(send("hangs/c").await.unwrap_err().is_timeout());
        let list = async |test: &str| -> Vec<Value> {
            let answer = http.get(format!("{base}/{test}")).send().await.unwrap();
            answer.json().await.unwrap()
        };
        let (a, b) = (list("a").await, list("b").await);
        assert_eq!((a.len(), b.len(), list("c").await.len()), (6, 2, 2));
        assert_eq!(a[0]["headers"]["webhook-id"], "m1");
        let body = STANDARD.decode(a[0]["body"].as_str().unwrap()).unwrap();
        assert_eq!(body, "raw \u{e9}".as_bytes());
        assert!(list("nobody").await.is_empty());
    }
}
