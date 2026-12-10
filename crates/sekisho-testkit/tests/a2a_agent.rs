//! The mock A2A agents answer both protocol versions, keep their tasks and
//! log what reaches them; their cards and calls share a path.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sekisho_testkit::{a2a_agent, agents};
use serde_json::{Value, json};

async fn start() -> String {
    let cards = Arc::new(Mutex::new(HashMap::from([(
        "weather/.well-known/agent-card.json".to_owned(),
        json!({ "name": "weather" }),
    )])));
    let app = agents::router(cards).merge(a2a_agent::router());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

async fn rpc(base: &str, agent: &str, method: &str, params: Value) -> Value {
    reqwest::Client::new()
        .post(format!("{base}/a2a/{agent}"))
        .header("x-probe", "yes")
        .json(&json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn message(text: &str) -> Value {
    json!({ "message": { "parts": [{ "text": text }] } })
}

#[tokio::test]
async fn both_versions_make_and_keep_tasks() {
    let base = start().await;
    let sent = rpc(&base, "weather", "SendMessage", message("hi")).await;
    assert_eq!(sent["id"], 7);
    let task = &sent["result"]["task"];
    let id = task["id"].as_str().unwrap();
    assert_eq!(task["status"]["state"], "TASK_STATE_COMPLETED");
    let context = task["contextId"].as_str().unwrap();

    let got = rpc(&base, "weather", "GetTask", json!({ "id": id })).await;
    assert_eq!(got["result"]["id"], id);
    assert_eq!(got["result"]["contextId"], context);
    // Tasks belong to their agent.
    let other = rpc(&base, "other", "GetTask", json!({ "id": id })).await;
    assert_eq!(other["error"]["code"], -32001);
    let missing = rpc(&base, "weather", "GetTask", json!({ "id": "nope" })).await;
    assert_eq!(missing["error"]["code"], -32001);
    // A message may continue a task and bring its own context.
    let again = rpc(
        &base,
        "weather",
        "SendMessage",
        json!({ "message": { "taskId": id, "parts": [] } }),
    )
    .await;
    assert_eq!(again["result"]["task"]["id"], id);
    let unknown = rpc(
        &base,
        "weather",
        "SendMessage",
        json!({ "message": { "taskId": "nope", "parts": [] } }),
    )
    .await;
    assert_eq!(unknown["error"]["code"], -32001);
    let chosen = rpc(
        &base,
        "weather",
        "SendMessage",
        json!({ "message": { "contextId": "mine", "parts": [] } }),
    )
    .await;
    assert_eq!(chosen["result"]["task"]["contextId"], "mine");

    let old = rpc(&base, "legacy", "message/send", message("hi")).await;
    assert_eq!(old["result"]["kind"], "task");
    assert_eq!(old["result"]["status"]["state"], "completed");
    let old_id = old["result"]["id"].as_str().unwrap();
    let old_got = rpc(&base, "legacy", "tasks/get", json!({ "id": old_id })).await;
    assert_eq!(old_got["result"]["id"], old_id);
    let canceled = rpc(&base, "legacy", "tasks/cancel", json!({ "id": old_id })).await;
    assert_eq!(canceled["result"]["status"]["state"], "canceled");

    let refused = rpc(&base, "weather", "SomethingElse", json!({})).await;
    assert_eq!(refused["error"]["code"], -32601);
}

#[tokio::test]
async fn a_stream_sends_the_task_then_updates_and_a_hung_up_one_is_logged() {
    let base = start().await;
    let post = |agent: &str, method: &str, text: &str| {
        reqwest::Client::new()
            .post(format!("{base}/a2a/{agent}"))
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": message(text) }))
            .send()
    };
    let finished = post("weather", "SendStreamingMessage", "stream:2")
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let events: Vec<Value> = finished
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(events.len(), 3, "{finished}");
    assert!(events[0]["result"]["task"]["id"].is_string());
    assert_eq!(events[2]["result"]["statusUpdate"]["final"], true);

    let old = post("legacy", "message/stream", "stream:1")
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(old.contains("\"kind\":\"status-update\""), "{old}");

    // A stream that is never finished; the caller hangs up after the first.
    let mut forever = post("weather", "SendStreamingMessage", "forever")
        .await
        .unwrap();
    assert!(forever.chunk().await.unwrap().is_some());
    drop(forever);
    let mut closed = None;
    for _ in 0..50 {
        let log: Vec<Value> = reqwest::get(format!("{base}/a2a-requests/weather"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        closed = log.iter().find_map(|e| e["stream_closed"].as_u64());
        if closed.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(closed.is_some_and(|n| n >= 1));

    // And one the agent breaks off ends without a final event.
    let broken = post("weather", "SendStreamingMessage", "drop")
        .await
        .unwrap();
    let text = broken.text().await;
    let seen = text.unwrap_or_default();
    assert!(!seen.contains("\"final\":true"), "{seen}");
}

#[tokio::test]
async fn what_reaches_an_agent_is_logged_and_its_card_shares_the_path() {
    let base = start().await;
    rpc(&base, "weather", "SendMessage", message("hi")).await;
    let log: Vec<Value> = reqwest::get(format!("{base}/a2a-requests/weather"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["method"], "POST");
    assert_eq!(log[0]["path"], "/a2a/weather");
    assert_eq!(log[0]["headers"]["x-probe"], "yes");
    assert!(log[0]["body"].as_str().unwrap().contains("SendMessage"));
    let none: Vec<Value> = reqwest::get(format!("{base}/a2a-requests/nobody"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(none.is_empty());

    let card: Value = reqwest::get(format!("{base}/a2a/weather/.well-known/agent-card.json"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(card["name"], "weather");
    // Only the agent's own path takes a call.
    let wrong = reqwest::Client::new()
        .post(format!("{base}/a2a/weather/extra"))
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 404);
}

fn state_of(answer: &Value) -> &str {
    answer["result"]["status"]["state"]
        .as_str()
        .or_else(|| answer["result"]["task"]["status"]["state"].as_str())
        .unwrap_or_else(|| panic!("no state in {answer}"))
}

#[tokio::test]
async fn a_task_can_work_for_a_while_end_in_any_state_and_refuse_to_be_canceled() {
    let base = start().await;

    // `later:MS:X` works for MS milliseconds, then is what X makes it.
    let sent = rpc(
        &base,
        "legacy",
        "message/send",
        message("later:300:done:the answer"),
    )
    .await;
    assert_eq!(state_of(&sent), "working");
    let id = sent["result"]["id"].as_str().unwrap().to_owned();
    let early = rpc(&base, "legacy", "tasks/get", json!({ "id": id })).await;
    assert_eq!(state_of(&early), "working");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let late = rpc(&base, "legacy", "tasks/get", json!({ "id": id })).await;
    assert_eq!(state_of(&late), "completed");
    assert_eq!(
        late["result"]["artifacts"][0]["parts"][0]["text"],
        "the answer"
    );

    // `state:NAME:SAID` is a task in that state, with that status message.
    for name in ["submitted", "auth-required", "rejected", "canceled"] {
        let sent = rpc(
            &base,
            "weather",
            "SendMessage",
            message(&format!("state:{name}:because")),
        )
        .await;
        let wire = format!("TASK_STATE_{}", name.to_ascii_uppercase());
        assert_eq!(state_of(&sent), wire, "{name}");
        assert_eq!(
            sent["result"]["task"]["status"]["message"]["parts"][0]["text"],
            "because"
        );
    }

    // A canceled task stays canceled; `nocancel:` can't be.
    let sent = rpc(
        &base,
        "weather",
        "SendMessage",
        message("later:60000:done:x"),
    )
    .await;
    let id = sent["result"]["task"]["id"].as_str().unwrap().to_owned();
    let canceled = rpc(&base, "weather", "CancelTask", json!({ "id": id })).await;
    assert_eq!(state_of(&canceled), "TASK_STATE_CANCELED");
    let after = rpc(&base, "weather", "GetTask", json!({ "id": id })).await;
    assert_eq!(state_of(&after), "TASK_STATE_CANCELED");

    let sent = rpc(
        &base,
        "weather",
        "SendMessage",
        message("later:60000:nocancel:done:x"),
    )
    .await;
    let id = sent["result"]["task"]["id"].as_str().unwrap().to_owned();
    let refused = rpc(&base, "weather", "CancelTask", json!({ "id": id })).await;
    assert_eq!(refused["error"]["code"], -32002);
    let still = rpc(&base, "weather", "GetTask", json!({ "id": id })).await;
    assert_eq!(state_of(&still), "TASK_STATE_WORKING");
}

#[tokio::test]
async fn an_answer_can_be_held_back_and_then_names_no_task() {
    let base = start().await;
    let started = std::time::Instant::now();
    let sent = rpc(
        &base,
        "weather",
        "SendMessage",
        message("wait:400:say:late hello"),
    )
    .await;
    assert!(started.elapsed() >= Duration::from_millis(400));
    assert_eq!(sent["result"]["message"]["parts"][0]["text"], "late hello");
    assert!(sent["result"]["task"].is_null());
}
