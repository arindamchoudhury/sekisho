"""Task 10: tests/e2e.rs's helpers move to src/lib.rs (shared with
tests/people.rs), with admin calls on an admin session."""
import re

E2E = 'crates/sekisho-e2e/tests/e2e.rs'
LIB = 'crates/sekisho-e2e/src/lib.rs'

src = open(E2E, encoding='utf-8').read()
first = src.index('#[tokio::test]')
prefix, tests = src[:first], src[first:]

# Drop the module docs and the imports; keep constants and helpers.
body = prefix[prefix.index('const ADMIN: &str'):]
body = re.sub(r'^const ', 'pub const ', body, flags=re.M)
body = re.sub(r'^fn ', 'pub fn ', body, flags=re.M)
body = re.sub(r'^async fn ', 'pub async fn ', body, flags=re.M)


def rep(old, new):
    global body
    assert body.count(old) == 1, old
    body = body.replace(old, new)


rep('''pub async fn admin(method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = http()
        .request(method.parse().unwrap(), format!("{ADMIN}{path}"))
        .bearer_auth(BOOTSTRAP);
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = req
        .send()
        .await
        .expect("admin API reachable (is the stack up?)");
    let status = resp.status();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}''', '''/// A call to Sekisho's API as the admin (see [`admin_token`]). A 401 (the
/// admin's session ended, say by a restart's lost cache) signs in again once.
pub async fn admin(method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let (status, answer) = by(&admin_token().await, method, path, body.clone()).await;
    if status != StatusCode::UNAUTHORIZED {
        return (status, answer);
    }
    *ADMIN_SESSION.lock().await = None;
    by(&admin_token().await, method, path, body).await
}

/// A call to Sekisho's API with this access token.
pub async fn by(token: &str, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = http()
        .request(method.parse().unwrap(), format!("{ADMIN}{path}"))
        .bearer_auth(token);
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = req
        .send()
        .await
        .expect("Sekisho's API reachable (is the stack up?)");
    let status = resp.status();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}''')
rep('''        Some(json!({ "models": models })),''', '''        Some(json!({ "models": models, "access_groups": [GROUP] })),''')
rep('''/// A fresh key for `env`: (id, token).
pub async fn new_key(env: &str) -> (String, String) {
    let (s, body) = admin(
        "POST",
        &format!("/api/v1/environments/{env}/keys"),
        Some(json!({ "owner": "e2e@example.com", "name": unique("key") })),
    )
    .await;''', '''/// A fresh key of the admin's for `env`: (id, token). Keys are made by
/// their owners; the admin is in [`GROUP`], which every test environment
/// admits.
pub async fn new_key(env: &str) -> (String, String) {
    let (s, body) = admin(
        "POST",
        "/api/v1/me/keys",
        Some(json!({ "environment": env, "name": unique("key") })),
    )
    .await;''')

head = open(LIB, encoding='utf-8').read()
lib = '''//! End-to-end acceptance tests against the stack in
//! `e2e/docker-compose.yml`: `tests/e2e.rs` (plans 1 to 1c) and
//! `tests/people.rs` (plan 2's sign-in and people). They are ignored by
//! default:
//!
//! ```text
//! docker compose -f e2e/docker-compose.yml up -d --build --wait
//! cargo test -p sekisho-e2e -- --ignored --test-threads=1
//! docker compose -f e2e/docker-compose.yml down -v
//! ```
//!
//! This library holds what both share: the stack's addresses, calls to
//! Sekisho's API as the admin, and a browser that signs people in through
//! Dex (the code flow and the device flow).

mod sign_in;

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

pub use sign_in::*;

''' + body.rstrip('\n') + '\n'
open(LIB, 'w', encoding='utf-8', newline='\n').write(lib)

new_head = '''//! The acceptance tests of plans 1, 1b and 1c, against the stack in
//! `e2e/docker-compose.yml`. Ignored by default; run with the stack up:
//!   cargo test -p sekisho-e2e -- --ignored --test-threads=1

use std::time::Duration;

use reqwest::{Client, StatusCode};
use sekisho_e2e::*;
use sekisho_hooks::tokens::count_text;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

'''
open(E2E, 'w', encoding='utf-8', newline='\n').write(new_head + tests)
print('split done')
