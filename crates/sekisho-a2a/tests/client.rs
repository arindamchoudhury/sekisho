//! Sekisho's A2A client, both protocol versions, against a scripted agent.
//! Time is paused, so a 270-second call takes no time and the clock is exact.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use sekisho_a2a::A2aVersion;
use sekisho_a2a::client::{
    ANSWER_LIMIT, Answer, Body, Client, ClientError, EVENT_LIMIT, Failure, FileContent, Observer,
    Outcome, Part, Question, Reply, Settings, State, Transport, send_request,
};
use serde_json::{Value, json};
use tokio::time::Instant;

const VERSIONS: [A2aVersion; 2] = [A2aVersion::V03, A2aVersion::V10];

// ---------------------------------------------------------------- the wire

/// The shapes an agent of one version sends.
#[derive(Clone, Copy)]
struct Wire(A2aVersion);

impl Wire {
    fn state(self, name: &str) -> String {
        match self.0 {
            A2aVersion::V10 => format!("TASK_STATE_{}", name.to_uppercase().replace('-', "_")),
            A2aVersion::V03 => name.to_owned(),
        }
    }

    fn text(self, text: &str) -> Value {
        match self.0 {
            A2aVersion::V10 => json!({ "text": text }),
            A2aVersion::V03 => json!({ "kind": "text", "text": text }),
        }
    }

    fn status(self, state: &str, text: Option<&str>) -> Value {
        let mut status = json!({ "state": self.state(state) });
        if let Some(text) = text {
            status["message"] = json!({
                "role": match self.0 { A2aVersion::V10 => "ROLE_AGENT", A2aVersion::V03 => "agent" },
                "parts": [self.text(text)],
            });
        }
        status
    }

    fn artifact(self, id: &str, texts: &[&str]) -> Value {
        let parts: Vec<Value> = texts.iter().map(|t| self.text(t)).collect();
        json!({ "artifactId": id, "name": id, "parts": parts })
    }

    /// The task itself, as `GetTask` returns it.
    fn bare_task(self, id: &str, state: &str, text: Option<&str>, artifacts: Vec<Value>) -> Value {
        let mut task = json!({
            "id": id,
            "contextId": "ctx-1",
            "status": self.status(state, text),
            "artifacts": artifacts,
        });
        if self.0 == A2aVersion::V03 {
            task["kind"] = json!("task");
        }
        task
    }

    /// A task as a send's answer or a stream's event carries it.
    fn task(self, id: &str, state: &str, text: Option<&str>, artifacts: Vec<Value>) -> Value {
        let task = self.bare_task(id, state, text, artifacts);
        match self.0 {
            A2aVersion::V10 => json!({ "task": task }),
            A2aVersion::V03 => task,
        }
    }

    fn message(self, text: &str) -> Value {
        match self.0 {
            A2aVersion::V10 => json!({ "message": {
                "messageId": "m-1", "role": "ROLE_AGENT", "contextId": "ctx-1",
                "parts": [self.text(text)],
            }}),
            A2aVersion::V03 => json!({
                "kind": "message", "messageId": "m-1", "role": "agent", "contextId": "ctx-1",
                "parts": [self.text(text)],
            }),
        }
    }

    fn status_event(self, task: &str, state: &str, text: Option<&str>, last: bool) -> Value {
        match self.0 {
            A2aVersion::V10 => json!({ "statusUpdate": {
                "taskId": task, "contextId": "ctx-1", "status": self.status(state, text),
            }}),
            A2aVersion::V03 => json!({
                "kind": "status-update", "taskId": task, "contextId": "ctx-1",
                "status": self.status(state, text), "final": last,
            }),
        }
    }

    fn artifact_event(self, task: &str, artifact: Value, append: bool) -> Value {
        match self.0 {
            A2aVersion::V10 => json!({ "artifactUpdate": {
                "taskId": task, "contextId": "ctx-1", "artifact": artifact, "append": append,
            }}),
            A2aVersion::V03 => json!({
                "kind": "artifact-update", "taskId": task, "contextId": "ctx-1",
                "artifact": artifact, "append": append,
            }),
        }
    }

    fn send_methods(self) -> [&'static str; 2] {
        match self.0 {
            A2aVersion::V10 => ["SendMessage", "SendStreamingMessage"],
            A2aVersion::V03 => ["message/send", "message/stream"],
        }
    }

    fn get_method(self) -> &'static str {
        match self.0 {
            A2aVersion::V10 => "GetTask",
            A2aVersion::V03 => "tasks/get",
        }
    }

    fn subscribe_method(self) -> &'static str {
        match self.0 {
            A2aVersion::V10 => "SubscribeToTask",
            A2aVersion::V03 => "tasks/resubscribe",
        }
    }
}

// ------------------------------------------------------ the scripted agent

/// One thing the agent's body does.
enum S {
    /// A result, wrapped in a response for the request's id.
    Event(Value),
    /// A JSON-RPC error.
    Error(i64, &'static str),
    /// A result for another request's id.
    Wrong(Value),
    /// Bytes as they are (an event's data, or any chunk).
    Raw(Vec<u8>),
    /// A pause.
    Wait(Duration),
    /// The connection breaks.
    Cut,
    /// Nothing more ever comes.
    Hang,
}

struct Entry {
    fail: Option<Failure>,
    status: u16,
    events: bool,
    steps: Vec<S>,
}

/// A plain JSON answer.
fn json_reply(step: S) -> Entry {
    Entry {
        fail: None,
        status: 200,
        events: false,
        steps: vec![step],
    }
}

/// A stream of events.
fn stream(steps: Vec<S>) -> Entry {
    Entry {
        fail: None,
        status: 200,
        events: true,
        steps,
    }
}

fn http_status(status: u16) -> Entry {
    Entry {
        fail: None,
        status,
        events: false,
        steps: vec![],
    }
}

fn refused(text: &str) -> Entry {
    Entry {
        fail: Some(Failure::Refused(text.to_owned())),
        status: 0,
        events: false,
        steps: vec![],
    }
}

enum Item {
    Chunk(Vec<u8>),
    Sleep(Duration),
    Until(Instant),
    Cut,
    Hang,
}

struct ScriptBody(VecDeque<Item>);

#[async_trait]
impl Body for ScriptBody {
    async fn chunk(&mut self) -> Result<Option<Vec<u8>>, String> {
        // Cancel-safe: a read the client gives up on and repeats finds the
        // script where it was, and a pause still ends at its own time.
        loop {
            match self.0.front_mut() {
                None => return Ok(None),
                Some(Item::Chunk(_)) => {
                    let Some(Item::Chunk(bytes)) = self.0.pop_front() else {
                        unreachable!()
                    };
                    return Ok(Some(bytes));
                }
                Some(item @ Item::Sleep(_)) => {
                    let Item::Sleep(d) = *item else {
                        unreachable!()
                    };
                    *item = Item::Until(Instant::now() + d);
                }
                Some(Item::Until(at)) => {
                    tokio::time::sleep_until(*at).await;
                    self.0.pop_front();
                }
                Some(Item::Cut) => {
                    self.0.pop_front();
                    return Err("connection reset".into());
                }
                Some(Item::Hang) => std::future::pending::<()>().await,
            }
        }
    }
}

struct Agent {
    script: Mutex<VecDeque<Entry>>,
    log: Mutex<Vec<(Duration, Value)>>,
    start: Instant,
}

impl Agent {
    fn new(entries: Vec<Entry>) -> Self {
        Self {
            script: Mutex::new(entries.into()),
            log: Mutex::new(Vec::new()),
            start: Instant::now(),
        }
    }

    fn methods(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|(_, v)| v["method"].as_str().unwrap().to_owned())
            .collect()
    }

    fn times(&self) -> Vec<u64> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|(t, _)| t.as_secs())
            .collect()
    }

    fn sent_messages(&self, wire: Wire) -> usize {
        self.methods()
            .iter()
            .filter(|m| wire.send_methods().contains(&m.as_str()))
            .count()
    }

    fn request(&self, index: usize) -> Value {
        self.log.lock().unwrap()[index].1.clone()
    }
}

#[async_trait]
impl Transport for Agent {
    async fn post(&self, body: Vec<u8>) -> Result<Reply, Failure> {
        let request: Value = serde_json::from_slice(&body).expect("the client sends JSON");
        assert_eq!(request["jsonrpc"], "2.0");
        let id = request["id"].clone();
        self.log
            .lock()
            .unwrap()
            .push((self.start.elapsed(), request));
        let entry = self
            .script
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| Failure::Unreachable("the script has no more replies".into()))?;
        if let Some(failure) = entry.fail {
            return Err(failure);
        }
        let wrap =
            |result: &Value, id: &Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
        let mut items: VecDeque<Item> = VecDeque::new();
        for step in &entry.steps {
            let bytes = |v: Value| {
                let text = v.to_string();
                if entry.events {
                    format!("data: {text}\n\n").into_bytes()
                } else {
                    text.into_bytes()
                }
            };
            match step {
                S::Event(result) => items.push_back(Item::Chunk(bytes(wrap(result, &id)))),
                S::Error(code, message) => items.push_back(Item::Chunk(bytes(json!({
                    "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message },
                })))),
                S::Wrong(result) => items.push_back(Item::Chunk(bytes(wrap(result, &json!(9999))))),
                S::Raw(raw) => items.push_back(Item::Chunk(raw.clone())),
                S::Wait(d) => items.push_back(Item::Sleep(*d)),
                S::Cut => items.push_back(Item::Cut),
                S::Hang => items.push_back(Item::Hang),
            }
        }
        Ok(Reply {
            status: entry.status,
            events: entry.events,
            body: Box::new(ScriptBody(items)),
        })
    }
}

#[derive(Default)]
struct Watcher {
    answers: Vec<Value>,
    progress: Vec<(Duration, String)>,
    refuse: Option<String>,
    start: Option<Instant>,
}

impl Watcher {
    fn new() -> Self {
        Self {
            start: Some(Instant::now()),
            ..Self::default()
        }
    }

    fn progress_times(&self) -> Vec<u64> {
        self.progress.iter().map(|(t, _)| t.as_secs()).collect()
    }
}

#[async_trait]
impl Observer for Watcher {
    async fn answer(&mut self, value: &Value) -> Result<(), String> {
        if let Some(why) = &self.refuse {
            return Err(why.clone());
        }
        self.answers.push(value.clone());
        Ok(())
    }

    async fn progress(&mut self, note: &str) {
        let at = self.start.map(|s| s.elapsed()).unwrap_or_default();
        self.progress.push((at, note.to_owned()));
    }
}

fn question(streaming: bool) -> Question<'static> {
    Question {
        text: "what is the weather?",
        message_id: "msg-1",
        context_id: None,
        task_id: None,
        streaming,
    }
}

async fn ask(
    version: A2aVersion,
    agent: &Agent,
    streaming: bool,
    watcher: &mut Watcher,
) -> Result<Outcome, ClientError> {
    Client {
        version,
        transport: agent,
        settings: Settings::default(),
    }
    .ask(&question(streaming), watcher)
    .await
}

fn done(outcome: Result<Outcome, ClientError>) -> Answer {
    match outcome {
        Ok(Outcome::Done(answer)) => answer,
        other => panic!("expected a finished answer, got {other:?}"),
    }
}

fn texts(answer: &Answer) -> Vec<String> {
    answer
        .parts()
        .into_iter()
        .filter_map(|p| match p {
            Part::Text(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------ the requests

#[test]
fn requests_use_each_versions_method_and_shape() {
    let q = Question {
        text: "hello",
        message_id: "m-9",
        context_id: Some("ctx-7"),
        task_id: Some("task-7"),
        streaming: false,
    };
    let v10: Value = serde_json::from_slice(&send_request(A2aVersion::V10, &q, 4)).unwrap();
    assert_eq!(v10["method"], "SendMessage");
    assert_eq!(v10["id"], 4);
    assert_eq!(v10["params"]["message"]["role"], "ROLE_USER");
    assert_eq!(v10["params"]["message"]["parts"][0]["text"], "hello");
    assert_eq!(v10["params"]["message"]["contextId"], "ctx-7");
    assert_eq!(v10["params"]["message"]["taskId"], "task-7");
    assert_eq!(v10["params"]["message"]["messageId"], "m-9");

    let v03: Value = serde_json::from_slice(&send_request(A2aVersion::V03, &q, 5)).unwrap();
    assert_eq!(v03["method"], "message/send");
    assert_eq!(v03["params"]["message"]["role"], "user");
    assert_eq!(v03["params"]["message"]["kind"], "message");
    assert_eq!(v03["params"]["message"]["parts"][0]["kind"], "text");

    let streaming = Question {
        streaming: true,
        context_id: None,
        task_id: None,
        ..q
    };
    let v10: Value = serde_json::from_slice(&send_request(A2aVersion::V10, &streaming, 1)).unwrap();
    assert_eq!(v10["method"], "SendStreamingMessage");
    assert!(v10["params"]["message"].get("contextId").is_none());
    assert!(v10["params"]["message"].get("taskId").is_none());
    let v03: Value = serde_json::from_slice(&send_request(A2aVersion::V03, &streaming, 1)).unwrap();
    assert_eq!(v03["method"], "message/stream");
}

// ------------------------------------------------------------ the answers

#[tokio::test(start_paused = true)]
async fn a_message_is_the_answer() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![json_reply(S::Event(w.message("It is sunny.")))]);
        let answer = done(ask(v, &agent, false, &mut Watcher::new()).await);
        assert_eq!(answer.state, State::Completed, "{v:?}");
        assert_eq!(texts(&answer), ["It is sunny."], "{v:?}");
        assert_eq!(answer.context_id.as_deref(), Some("ctx-1"), "{v:?}");
        assert_eq!(agent.sent_messages(w), 1, "{v:?}");
        assert_eq!(agent.methods().len(), 1, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_finished_task_answers_with_its_status_message() {
    for v in VERSIONS {
        let w = Wire(v);
        let task = w.task(
            "t-1",
            "completed",
            Some("Done: 21 degrees."),
            vec![w.artifact("a-1", &["ignored while a message exists"])],
        );
        let agent = Agent::new(vec![json_reply(S::Event(task))]);
        let answer = done(ask(v, &agent, false, &mut Watcher::new()).await);
        assert_eq!(answer.state, State::Completed, "{v:?}");
        assert_eq!(answer.task_id.as_deref(), Some("t-1"), "{v:?}");
        assert_eq!(texts(&answer), ["Done: 21 degrees."], "{v:?}");
        assert_eq!(agent.sent_messages(w), 1, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn artifacts_are_the_answer_when_there_is_no_status_message() {
    for v in VERSIONS {
        let w = Wire(v);
        let task = w.task(
            "t-1",
            "completed",
            None,
            vec![
                w.artifact("a-1", &["first"]),
                w.artifact("a-2", &["second"]),
            ],
        );
        let agent = Agent::new(vec![json_reply(S::Event(task))]);
        let answer = done(ask(v, &agent, false, &mut Watcher::new()).await);
        assert_eq!(texts(&answer), ["first", "second"], "{v:?}");
        assert_eq!(answer.artifacts.len(), 2, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_stream_ends_with_the_final_state_and_its_artifacts() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![stream(vec![
            S::Event(w.task("t-1", "submitted", None, vec![])),
            S::Event(w.status_event("t-1", "working", Some("Looking it up"), false)),
            S::Event(w.artifact_event("t-1", w.artifact("a-1", &["Sunny."]), false)),
            S::Event(w.status_event("t-1", "completed", None, true)),
        ])]);
        let mut watcher = Watcher::new();
        let answer = done(ask(v, &agent, true, &mut watcher).await);
        assert_eq!(answer.state, State::Completed, "{v:?}");
        assert_eq!(texts(&answer), ["Sunny."], "{v:?}");
        assert_eq!(
            agent.methods().len(),
            1,
            "no follow-up after a final state, {v:?}"
        );
        assert_eq!(watcher.answers.len(), 4, "{v:?}");
        assert!(
            watcher.progress.iter().any(|(_, n)| n == "Looking it up"),
            "the agent's own words are the progress note, {v:?}: {:?}",
            watcher.progress
        );
    }
}

#[tokio::test(start_paused = true)]
async fn one_artifact_in_three_chunks_is_one_artifact() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![stream(vec![
            S::Event(w.task("t-1", "working", None, vec![])),
            S::Event(w.artifact_event("t-1", w.artifact("report", &["one "]), false)),
            S::Event(w.artifact_event("t-1", w.artifact("report", &["two "]), true)),
            S::Event(w.artifact_event("t-1", w.artifact("report", &["three"]), true)),
            S::Event(w.status_event("t-1", "completed", None, true)),
        ])]);
        let answer = done(ask(v, &agent, true, &mut Watcher::new()).await);
        assert_eq!(answer.artifacts.len(), 1, "{v:?}");
        assert_eq!(answer.artifacts[0].id, "report", "{v:?}");
        assert_eq!(texts(&answer), ["one ", "two ", "three"], "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn every_state_is_read() {
    let finals = [
        ("completed", State::Completed),
        ("failed", State::Failed),
        ("canceled", State::Canceled),
        ("rejected", State::Rejected),
    ];
    let waiting = [
        ("input-required", State::InputRequired),
        ("auth-required", State::AuthRequired),
    ];
    for v in VERSIONS {
        let w = Wire(v);
        for (name, state) in finals.into_iter().chain(waiting) {
            let agent = Agent::new(vec![json_reply(S::Event(w.task(
                "t-1",
                name,
                Some("the agent's words"),
                vec![],
            )))]);
            let answer = done(ask(v, &agent, false, &mut Watcher::new()).await);
            assert_eq!(answer.state, state, "{v:?} {name}");
            assert_eq!(texts(&answer), ["the agent's words"], "{v:?} {name}");
            assert_eq!(answer.task_id.as_deref(), Some("t-1"), "{v:?} {name}");
            assert_eq!(agent.methods().len(), 1, "settled at once, {v:?} {name}");
            assert_eq!(state.is_final(), finals.iter().any(|(_, s)| *s == state));
            assert_eq!(
                state.is_interrupted(),
                waiting.iter().any(|(_, s)| *s == state)
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn parts_of_every_kind_are_read() {
    let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG");
    for v in VERSIONS {
        let parts = match v {
            A2aVersion::V10 => json!([
                { "text": "hello" },
                { "data": { "temp": 21 } },
                { "raw": png, "filename": "map.png", "mediaType": "image/png" },
                { "url": "https://files.example/report.pdf", "filename": "report.pdf",
                  "mediaType": "application/pdf" },
            ]),
            A2aVersion::V03 => json!([
                { "kind": "text", "text": "hello" },
                { "kind": "data", "data": { "temp": 21 } },
                { "kind": "file", "file": { "bytes": png, "name": "map.png", "mimeType": "image/png" } },
                { "kind": "file", "file": { "uri": "https://files.example/report.pdf",
                  "name": "report.pdf", "mimeType": "application/pdf" } },
            ]),
        };
        let message = match v {
            A2aVersion::V10 => {
                json!({ "message": { "messageId": "m", "role": "ROLE_AGENT", "parts": parts } })
            }
            A2aVersion::V03 => {
                json!({ "kind": "message", "messageId": "m", "role": "agent", "parts": parts })
            }
        };
        let agent = Agent::new(vec![json_reply(S::Event(message))]);
        let answer = done(ask(v, &agent, false, &mut Watcher::new()).await);
        let parts = answer.parts();
        assert_eq!(parts.len(), 4, "{v:?}");
        assert_eq!(parts[0], &Part::Text("hello".into()), "{v:?}");
        assert_eq!(parts[1], &Part::Data(json!({ "temp": 21 })), "{v:?}");
        let Part::File(bytes) = parts[2] else {
            panic!("{v:?}: {:?}", parts[2])
        };
        assert_eq!(bytes.name.as_deref(), Some("map.png"), "{v:?}");
        assert_eq!(bytes.media_type.as_deref(), Some("image/png"), "{v:?}");
        assert_eq!(
            bytes.content,
            FileContent::Bytes(b"\x89PNG".to_vec()),
            "{v:?}"
        );
        let Part::File(link) = parts[3] else {
            panic!("{v:?}: {:?}", parts[3])
        };
        assert_eq!(
            link.content,
            FileContent::Uri("https://files.example/report.pdf".into()),
            "{v:?}"
        );
    }
}

// --------------------------------------------------------------- the faults

#[tokio::test(start_paused = true)]
async fn an_error_object_is_an_rpc_error() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![json_reply(S::Error(-32602, "bad params"))]);
        let error = ask(v, &agent, false, &mut Watcher::new())
            .await
            .unwrap_err();
        assert_eq!(
            error,
            ClientError::Rpc {
                code: -32602,
                message: "bad params".into()
            },
            "{v:?}"
        );
        assert!(error.to_string().contains("bad params"));
        assert_eq!(agent.sent_messages(w), 1, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_for_another_id_is_refused() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![json_reply(S::Wrong(w.message("not for you")))]);
        let mut watcher = Watcher::new();
        let error = ask(v, &agent, false, &mut watcher).await.unwrap_err();
        assert!(
            matches!(error, ClientError::Protocol(_)),
            "{v:?}: {error:?}"
        );
        assert!(
            watcher.answers.is_empty(),
            "the observer never saw it, {v:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn the_observer_can_refuse_an_answer() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![json_reply(S::Event(w.task(
            "t-1",
            "completed",
            None,
            vec![],
        )))]);
        let mut watcher = Watcher::new();
        watcher.refuse = Some("not your conversation".into());
        let error = ask(v, &agent, false, &mut watcher).await.unwrap_err();
        assert_eq!(
            error,
            ClientError::Stopped("not your conversation".into()),
            "{v:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_refusal_before_sending_sends_nothing() {
    for v in VERSIONS {
        let agent = Agent::new(vec![refused("the agent is quarantined")]);
        let error = ask(v, &agent, false, &mut Watcher::new())
            .await
            .unwrap_err();
        assert_eq!(
            error,
            ClientError::Refused("the agent is quarantined".into()),
            "{v:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_bad_status_is_unreachable() {
    for v in VERSIONS {
        let agent = Agent::new(vec![http_status(502)]);
        let error = ask(v, &agent, false, &mut Watcher::new())
            .await
            .unwrap_err();
        assert!(
            matches!(error, ClientError::Unreachable(_)),
            "{v:?}: {error:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn more_than_a_mebibyte_in_one_event_is_cut_and_noted() {
    for v in VERSIONS {
        let w = Wire(v);
        let big = "x".repeat(ANSWER_LIMIT + ANSWER_LIMIT / 2);
        let agent = Agent::new(vec![stream(vec![S::Event(w.message(&big))])]);
        let answer = done(ask(v, &agent, true, &mut Watcher::new()).await);
        assert!(answer.truncated, "{v:?}");
        let kept: usize = texts(&answer).iter().map(String::len).sum();
        assert_eq!(kept, ANSWER_LIMIT, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_within_the_limit_is_not_marked_cut() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![json_reply(S::Event(w.message("short")))]);
        assert!(
            !done(ask(v, &agent, false, &mut Watcher::new()).await).truncated,
            "{v:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn an_event_over_the_hard_limit_ends_the_call() {
    for v in VERSIONS {
        let w = Wire(v);
        let big = "x".repeat(EVENT_LIMIT + 10);
        let agent = Agent::new(vec![stream(vec![S::Event(w.message(&big))])]);
        let error = ask(v, &agent, true, &mut Watcher::new()).await.unwrap_err();
        assert_eq!(error, ClientError::TooLarge, "{v:?}");

        let agent = Agent::new(vec![json_reply(S::Event(w.message(&big)))]);
        let error = ask(v, &agent, false, &mut Watcher::new())
            .await
            .unwrap_err();
        assert_eq!(error, ClientError::TooLarge, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_event_that_isnt_json_ends_the_call() {
    for v in VERSIONS {
        let agent = Agent::new(vec![stream(vec![S::Raw(
            b"data: this is not json\n\n".to_vec(),
        )])]);
        let error = ask(v, &agent, true, &mut Watcher::new()).await.unwrap_err();
        assert!(
            matches!(error, ClientError::Protocol(_)),
            "{v:?}: {error:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn events_are_read_however_the_bytes_are_split_and_framed() {
    for v in VERSIONS {
        let w = Wire(v);
        let first = w.task("t-1", "working", None, vec![]);
        let last = w.status_event("t-1", "completed", Some("done"), true);
        let wire = format!(
            ": keep-alive\r\n\r\nevent: message\r\ndata: {}\r\n\r\ndata: {}\r\n\r\n",
            json!({ "jsonrpc": "2.0", "id": 1, "result": first }),
            json!({ "jsonrpc": "2.0", "id": 1, "result": last }),
        );
        // Seven bytes at a time, so a chunk ends inside every token.
        let steps = wire
            .as_bytes()
            .chunks(7)
            .map(|c| S::Raw(c.to_vec()))
            .collect();
        let agent = Agent::new(vec![stream(steps)]);
        let answer = done(ask(v, &agent, true, &mut Watcher::new()).await);
        assert_eq!(answer.state, State::Completed, "{v:?}");
        assert_eq!(texts(&answer), ["done"], "{v:?}");
    }
}

// --------------------------------------------- cut streams and long tasks

#[tokio::test(start_paused = true)]
async fn a_stream_cut_before_the_task_id_cannot_be_followed() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![stream(vec![S::Cut])]);
        let error = ask(v, &agent, true, &mut Watcher::new()).await.unwrap_err();
        let ClientError::NoTask(text) = error else {
            panic!("{v:?}: {error:?}")
        };
        assert!(text.contains("can't be fetched later"), "{v:?}: {text}");
        assert_eq!(agent.methods().len(), 1, "nothing is sent again, {v:?}");
        assert_eq!(agent.sent_messages(w), 1, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_stream_cut_after_the_task_id_resubscribes_once() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![
            stream(vec![
                S::Event(w.task("t-1", "working", None, vec![])),
                S::Cut,
            ]),
            stream(vec![
                S::Event(w.task("t-1", "working", None, vec![])),
                S::Event(w.status_event("t-1", "completed", Some("finished"), true)),
            ]),
        ]);
        let answer = done(ask(v, &agent, true, &mut Watcher::new()).await);
        assert_eq!(texts(&answer), ["finished"], "{v:?}");
        assert_eq!(
            agent.methods(),
            [w.send_methods()[1], w.subscribe_method()],
            "{v:?}"
        );
        assert_eq!(agent.request(1)["params"]["id"], "t-1", "{v:?}");
        assert_eq!(agent.sent_messages(w), 1, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_stream_cut_after_the_final_state_needs_nothing_more() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![stream(vec![
            S::Event(w.status_event("t-1", "working", None, false)),
            S::Event(w.status_event("t-1", "completed", Some("ok"), true)),
            S::Cut,
        ])]);
        let answer = done(ask(v, &agent, true, &mut Watcher::new()).await);
        assert_eq!(answer.state, State::Completed, "{v:?}");
        assert_eq!(agent.methods().len(), 1, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_stream_that_ends_without_a_final_state_is_picked_up_again() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![
            stream(vec![S::Event(w.task("t-1", "working", None, vec![]))]),
            stream(vec![S::Event(w.task(
                "t-1",
                "completed",
                Some("late"),
                vec![],
            ))]),
        ]);
        let answer = done(ask(v, &agent, true, &mut Watcher::new()).await);
        assert_eq!(texts(&answer), ["late"], "{v:?}");
        assert_eq!(agent.methods()[1], w.subscribe_method(), "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn when_resubscribing_fails_the_task_is_polled_2_4_8_then_10_seconds_apart() {
    for v in VERSIONS {
        let w = Wire(v);
        let working = |text: Option<&str>| S::Event(w.bare_task("t-1", "working", text, vec![]));
        let agent = Agent::new(vec![
            stream(vec![
                S::Event(w.task("t-1", "working", None, vec![])),
                S::Cut,
            ]),
            http_status(503), // the resubscribe
            json_reply(working(None)),
            json_reply(working(None)),
            json_reply(working(None)),
            json_reply(working(Some("almost"))),
            json_reply(S::Event(w.bare_task(
                "t-1",
                "completed",
                Some("all done"),
                vec![],
            ))),
        ]);
        let answer = done(ask(v, &agent, true, &mut Watcher::new()).await);
        assert_eq!(texts(&answer), ["all done"], "{v:?}");
        assert_eq!(
            agent.methods(),
            [
                w.send_methods()[1],
                w.subscribe_method(),
                w.get_method(),
                w.get_method(),
                w.get_method(),
                w.get_method(),
                w.get_method()
            ],
            "{v:?}"
        );
        assert_eq!(agent.times(), [0, 0, 2, 6, 14, 24, 34], "{v:?}");
        assert_eq!(agent.sent_messages(w), 1, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_poll_that_fails_is_tried_again() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![
            json_reply(S::Event(w.task("t-1", "working", None, vec![]))),
            http_status(500),
            Entry {
                fail: Some(Failure::Unreachable("connection refused".into())),
                status: 0,
                events: false,
                steps: vec![],
            },
            json_reply(S::Event(w.bare_task(
                "t-1",
                "completed",
                Some("back"),
                vec![],
            ))),
        ]);
        let answer = done(ask(v, &agent, false, &mut Watcher::new()).await);
        assert_eq!(texts(&answer), ["back"], "{v:?}");
        assert_eq!(agent.times(), [0, 2, 6, 14], "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_permanent_polling_error_ends_the_call_at_once() {
    for v in VERSIONS {
        let w = Wire(v);
        for entry in [
            json_reply(S::Error(-32001, "task not found")),
            http_status(404),
        ] {
            let agent = Agent::new(vec![
                json_reply(S::Event(w.task("t-1", "working", None, vec![]))),
                entry,
                json_reply(S::Event(w.bare_task(
                    "t-1",
                    "completed",
                    Some("never read"),
                    vec![],
                ))),
            ]);
            let error = ask(v, &agent, false, &mut Watcher::new())
                .await
                .unwrap_err();
            assert!(
                matches!(error, ClientError::Rpc { .. } | ClientError::Unreachable(_)),
                "{v:?}: {error:?}"
            );
            assert_eq!(agent.times(), [0, 2], "no third request, {v:?}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_task_still_working_at_270_seconds_is_reported_as_such() {
    for v in VERSIONS {
        let w = Wire(v);
        let mut entries = vec![json_reply(S::Event(w.task("t-1", "working", None, vec![])))];
        for _ in 0..40 {
            entries.push(json_reply(S::Event(w.bare_task(
                "t-1",
                "working",
                None,
                vec![],
            ))));
        }
        let agent = Agent::new(entries);
        let started = Instant::now();
        let outcome = ask(v, &agent, false, &mut Watcher::new()).await.unwrap();
        assert_eq!(
            outcome,
            Outcome::StillWorking {
                task_id: "t-1".into(),
                context_id: Some("ctx-1".into())
            },
            "{v:?}"
        );
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_secs(269) && waited <= Duration::from_secs(280),
            "{v:?}: {waited:?}"
        );
        assert_eq!(agent.sent_messages(w), 1, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_that_never_answers_ends_at_270_seconds() {
    for v in VERSIONS {
        let w = Wire(v);
        // The stream names the task, then goes silent; resubscribing is silent too.
        let agent = Agent::new(vec![
            stream(vec![
                S::Event(w.task("t-1", "working", None, vec![])),
                S::Hang,
            ]),
            stream(vec![S::Hang]),
        ]);
        let started = Instant::now();
        let outcome = ask(v, &agent, true, &mut Watcher::new()).await.unwrap();
        assert!(
            matches!(outcome, Outcome::StillWorking { .. }),
            "{v:?}: {outcome:?}"
        );
        assert!(
            started.elapsed() <= Duration::from_secs(280),
            "{v:?}: {:?}",
            started.elapsed()
        );
        assert_eq!(agent.sent_messages(w), 1, "{v:?}");

        // Silence before any task ID: the answer can't be fetched later.
        let agent = Agent::new(vec![stream(vec![S::Hang])]);
        let started = Instant::now();
        let error = ask(v, &agent, true, &mut Watcher::new()).await.unwrap_err();
        assert!(matches!(error, ClientError::NoTask(_)), "{v:?}: {error:?}");
        assert!(started.elapsed() <= Duration::from_secs(280), "{v:?}");
        assert_eq!(agent.methods().len(), 1, "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn progress_comes_every_20_seconds_while_the_agent_is_silent() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![
            stream(vec![
                S::Event(w.task("t-1", "working", None, vec![])),
                S::Hang,
            ]),
            stream(vec![S::Hang]),
        ]);
        let mut watcher = Watcher::new();
        ask(v, &agent, true, &mut watcher).await.unwrap();
        let times = watcher.progress_times();
        assert_eq!(&times[..3], [0, 20, 40], "{v:?}: {times:?}");
        assert!(
            times.windows(2).all(|p| p[1] - p[0] <= 21),
            "{v:?}: {times:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn progress_also_comes_while_polling() {
    for v in VERSIONS {
        let w = Wire(v);
        let mut entries = vec![json_reply(S::Event(w.task("t-1", "working", None, vec![])))];
        for _ in 0..30 {
            entries.push(json_reply(S::Event(w.bare_task(
                "t-1",
                "working",
                None,
                vec![],
            ))));
        }
        let agent = Agent::new(entries);
        let mut watcher = Watcher::new();
        ask(v, &agent, false, &mut watcher).await.unwrap();
        let times = watcher.progress_times();
        assert!(
            times.iter().filter(|t| **t >= 20).count() >= 10,
            "{v:?}: {times:?}"
        );
        assert!(
            times.windows(2).all(|p| p[1] - p[0] <= 21),
            "{v:?}: {times:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn the_agents_progress_words_are_passed_on_at_once() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![stream(vec![
            S::Event(w.task("t-1", "working", None, vec![])),
            S::Wait(Duration::from_secs(5)),
            S::Event(w.status_event("t-1", "working", Some("Checked 3 of 9 sources"), false)),
            S::Event(w.status_event("t-1", "completed", Some("done"), true)),
        ])]);
        let mut watcher = Watcher::new();
        ask(v, &agent, true, &mut watcher).await.unwrap();
        assert!(
            watcher
                .progress
                .iter()
                .any(|(t, n)| t.as_secs() == 5 && n == "Checked 3 of 9 sources"),
            "{v:?}: {:?}",
            watcher.progress
        );
    }
}

// ------------------------------------------------------------ fetching later

#[tokio::test(start_paused = true)]
async fn fetching_a_finished_task_asks_at_once() {
    for v in VERSIONS {
        let w = Wire(v);
        let agent = Agent::new(vec![json_reply(S::Event(w.bare_task(
            "t-1",
            "completed",
            Some("the answer"),
            vec![],
        )))]);
        let client = Client {
            version: v,
            transport: &agent,
            settings: Settings::default(),
        };
        let answer = done(
            client
                .fetch("t-1", Some("ctx-1"), &mut Watcher::new())
                .await,
        );
        assert_eq!(texts(&answer), ["the answer"], "{v:?}");
        assert_eq!(agent.methods(), [w.get_method()], "{v:?}");
        assert_eq!(agent.times(), [0], "{v:?}");
        assert_eq!(agent.request(0)["params"]["id"], "t-1", "{v:?}");
        assert_eq!(answer.context_id.as_deref(), Some("ctx-1"), "{v:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn fetching_a_task_that_is_still_working_waits_then_reports_it() {
    for v in VERSIONS {
        let w = Wire(v);
        let mut entries = Vec::new();
        for _ in 0..40 {
            entries.push(json_reply(S::Event(w.bare_task(
                "t-1",
                "working",
                None,
                vec![],
            ))));
        }
        let agent = Agent::new(entries);
        let client = Client {
            version: v,
            transport: &agent,
            settings: Settings::default(),
        };
        let outcome = client
            .fetch("t-1", None, &mut Watcher::new())
            .await
            .unwrap();
        assert_eq!(
            outcome,
            Outcome::StillWorking {
                task_id: "t-1".into(),
                context_id: Some("ctx-1".into())
            },
            "{v:?}"
        );
        assert_eq!(
            agent.sent_messages(w),
            0,
            "fetching sends no message, {v:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn fetching_an_unknown_task_fails_at_once() {
    for v in VERSIONS {
        let agent = Agent::new(vec![json_reply(S::Error(-32001, "task not found"))]);
        let client = Client {
            version: v,
            transport: &agent,
            settings: Settings::default(),
        };
        let error = client
            .fetch("t-9", None, &mut Watcher::new())
            .await
            .unwrap_err();
        assert!(matches!(error, ClientError::Rpc { .. }), "{v:?}: {error:?}");
        assert_eq!(agent.methods().len(), 1, "{v:?}");
    }
}
