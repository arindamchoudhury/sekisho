//! A site whose answers each test sets.

#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

#[derive(Clone, Default)]
struct Answers {
    json: Arc<Mutex<HashMap<String, Value>>>,
    redirects: Arc<Mutex<HashMap<String, String>>>,
    hits: Arc<Mutex<HashMap<String, usize>>>,
}

pub struct Site {
    pub base: String,
    answers: Answers,
}

async fn answer(State(a): State<Answers>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    *a.hits.lock().unwrap().entry(path.clone()).or_default() += 1;
    if let Some(to) = a.redirects.lock().unwrap().get(&path) {
        return (StatusCode::FOUND, [(header::LOCATION, to.clone())]).into_response();
    }
    match a.json.lock().unwrap().get(&path) {
        Some(value) => axum::Json(value.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

impl Site {
    pub async fn start() -> Self {
        let answers = Answers::default();
        let app = Router::new().fallback(answer).with_state(answers.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { base, answers }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    pub fn put(&self, path: &str, value: Value) {
        self.answers.json.lock().unwrap().insert(path.into(), value);
    }

    pub fn redirect(&self, path: &str, to: &str) {
        let to = self.url(to);
        self.answers
            .redirects
            .lock()
            .unwrap()
            .insert(path.into(), to);
    }

    pub fn hits(&self, path: &str) -> usize {
        self.answers
            .hits
            .lock()
            .unwrap()
            .get(path)
            .copied()
            .unwrap_or(0)
    }

    pub fn resource(&self, path: &str) -> Value {
        json!({ "resource": self.url(path), "authorization_servers": [self.url("/as")] })
    }

    pub fn metadata(&self, issuer: &str) -> Value {
        let issuer = self.url(issuer);
        json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/authorize"),
            "token_endpoint": format!("{issuer}/token"),
            "code_challenge_methods_supported": ["S256"],
        })
    }

    /// The usual two documents for the server at `path`.
    pub fn standard(&self, path: &str) {
        self.put(
            &format!("/.well-known/oauth-protected-resource{path}"),
            self.resource(path),
        );
        self.put(
            "/.well-known/oauth-authorization-server/as",
            self.metadata("/as"),
        );
    }
}
