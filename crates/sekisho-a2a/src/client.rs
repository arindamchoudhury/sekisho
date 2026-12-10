//! Sekisho's A2A client (D269): one question to an agent and its answer, for
//! JSON-RPC v1.0 and v0.3, with no IO of its own.
//!
//! The caller provides a [`Transport`] that sends one request body to the
//! agent and hands back the answer's bytes as they arrive. Everything else
//! is here: the request for each version, reading a JSON answer or a stream
//! of events, following a task after a stream is cut (resubscribe once, then
//! poll), progress, and the time the call may take.
//!
//! The message is sent **once**. Whatever goes wrong afterwards, only
//! `SubscribeToTask` and `GetTask` are sent for the same task, and when the
//! task's ID never arrived there is nothing to follow: the call fails and
//! says its answer can't be fetched later.

use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::rules::A2aVersion;

/// The most one event or one JSON answer may be.
pub const EVENT_LIMIT: usize = 8 * 1024 * 1024;
/// The most text, data and file bytes an [`Answer`] keeps, together.
pub const ANSWER_LIMIT: usize = 1024 * 1024;

/// What a call may take and how it reports on itself.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// After this long the call gives up waiting; the task goes on.
    pub total: Duration,
    /// Progress is sent at least this often.
    pub progress_every: Duration,
    /// The wait before the first poll, doubling up to `poll_max`.
    pub poll_first: Duration,
    pub poll_max: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            total: Duration::from_secs(270),
            progress_every: Duration::from_secs(20),
            poll_first: Duration::from_secs(2),
            poll_max: Duration::from_secs(10),
        }
    }
}

/// Why a request didn't reach the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Sekisho's own checks refused it; the text is for the model.
    Refused(String),
    /// The agent couldn't be reached.
    Unreachable(String),
}

/// The agent's answer to one request.
pub struct Reply {
    pub status: u16,
    /// Whether the body is a stream of server-sent events.
    pub events: bool,
    pub body: Box<dyn Body>,
}

/// An answer's body, chunk by chunk.
#[async_trait]
pub trait Body: Send {
    /// The next bytes, `None` at the end. An error is a broken connection.
    /// Cancel-safe: the client drops a read that waits too long, to report
    /// progress, and reads again.
    async fn chunk(&mut self) -> Result<Option<Vec<u8>>, String>;
}

/// Sends one request to the agent. It is where the route's checks are made
/// and the agent's credential is added.
#[async_trait]
pub trait Transport: Send + Sync {
    async fn post(&self, body: Vec<u8>) -> Result<Reply, Failure>;
}

/// What the caller wants to know as the call runs.
#[async_trait]
pub trait Observer: Send {
    /// Every JSON-RPC response with a result, before the client uses it. An
    /// error ends the call (an ID that isn't the caller's, say).
    async fn answer(&mut self, value: &Value) -> Result<(), String>;
    /// A note for the person waiting: the agent's own words, or its state.
    async fn progress(&mut self, note: &str);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientError {
    /// Sekisho's checks refused the request.
    Refused(String),
    Unreachable(String),
    /// The agent answered with a JSON-RPC error.
    Rpc {
        code: i64,
        message: String,
    },
    /// The agent answered with something that isn't A2A.
    Protocol(String),
    /// An event or answer larger than Sekisho reads.
    TooLarge,
    /// The task's ID never arrived, so the answer can't be fetched later.
    NoTask(String),
    /// The observer refused an answer.
    Stopped(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Refused(m) | ClientError::NoTask(m) | ClientError::Stopped(m) => {
                f.write_str(m)
            }
            ClientError::Unreachable(m) => write!(f, "the agent couldn't be reached: {m}"),
            ClientError::Rpc { message, .. } => write!(f, "the agent answered: {message}"),
            ClientError::Protocol(m) => write!(f, "the agent's answer wasn't understood: {m}"),
            ClientError::TooLarge => f.write_str("the agent's answer is larger than Sekisho reads"),
        }
    }
}

impl std::error::Error for ClientError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Submitted,
    Working,
    InputRequired,
    AuthRequired,
    Completed,
    Failed,
    Canceled,
    Rejected,
    Unknown,
}

impl State {
    fn parse(text: &str) -> State {
        let text = text.strip_prefix("TASK_STATE_").unwrap_or(text);
        match text.to_ascii_lowercase().replace('_', "-").as_str() {
            "submitted" => State::Submitted,
            "working" => State::Working,
            "input-required" => State::InputRequired,
            "auth-required" => State::AuthRequired,
            "completed" => State::Completed,
            "failed" => State::Failed,
            "canceled" | "cancelled" => State::Canceled,
            "rejected" => State::Rejected,
            _ => State::Unknown,
        }
    }

    /// Nothing more will happen to the task.
    pub fn is_final(self) -> bool {
        matches!(
            self,
            State::Completed | State::Failed | State::Canceled | State::Rejected
        )
    }

    /// The agent waits for the person.
    pub fn is_interrupted(self) -> bool {
        matches!(self, State::InputRequired | State::AuthRequired)
    }

    /// How the protocol (v0.3) writes it.
    pub fn name(self) -> &'static str {
        match self {
            State::Submitted => "submitted",
            State::Working => "working",
            State::InputRequired => "input-required",
            State::AuthRequired => "auth-required",
            State::Completed => "completed",
            State::Failed => "failed",
            State::Canceled => "canceled",
            State::Rejected => "rejected",
            State::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    Data(Value),
    File(File),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: Option<String>,
    pub media_type: Option<String>,
    pub content: FileContent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileContent {
    Bytes(Vec<u8>),
    Uri(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Artifact {
    pub id: String,
    pub name: Option<String>,
    pub parts: Vec<Part>,
}

/// What the agent said, as far as it has said it.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub state: State,
    pub task_id: Option<String>,
    pub context_id: Option<String>,
    /// A message, or the task's status message.
    pub message: Vec<Part>,
    pub artifacts: Vec<Artifact>,
    /// Content was dropped to keep the answer under [`ANSWER_LIMIT`].
    pub truncated: bool,
}

impl Answer {
    /// What to show: the message, or without one the artifacts, in order.
    pub fn parts(&self) -> Vec<&Part> {
        if !self.message.is_empty() {
            return self.message.iter().collect();
        }
        self.artifacts.iter().flat_map(|a| &a.parts).collect()
    }
}

/// How a call ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The agent answered, with the state it was in.
    Done(Answer),
    /// Time ran out with the task still working.
    StillWorking {
        task_id: String,
        context_id: Option<String>,
    },
}

/// A question to an agent.
#[derive(Clone, Debug)]
pub struct Question<'a> {
    pub text: &'a str,
    pub message_id: &'a str,
    pub context_id: Option<&'a str>,
    /// A task to continue, as an agent's `input-required` asks for.
    pub task_id: Option<&'a str>,
    /// Ask for events (the agent's card says it streams).
    pub streaming: bool,
}

pub struct Client<'a, T: Transport + ?Sized> {
    pub version: A2aVersion,
    pub transport: &'a T,
    pub settings: Settings,
}

/// The request for a question.
pub fn send_request(version: A2aVersion, q: &Question<'_>, id: u64) -> Vec<u8> {
    let (method, mut message) = match version {
        A2aVersion::V10 => (
            if q.streaming {
                "SendStreamingMessage"
            } else {
                "SendMessage"
            },
            json!({
                "messageId": q.message_id,
                "role": "ROLE_USER",
                "parts": [{ "text": q.text }],
            }),
        ),
        A2aVersion::V03 => (
            if q.streaming {
                "message/stream"
            } else {
                "message/send"
            },
            json!({
                "kind": "message",
                "messageId": q.message_id,
                "role": "user",
                "parts": [{ "kind": "text", "text": q.text }],
            }),
        ),
    };
    if let Some(context) = q.context_id {
        message["contextId"] = json!(context);
    }
    if let Some(task) = q.task_id {
        message["taskId"] = json!(task);
    }
    rpc(method, json!({ "message": message }), id)
}

fn get_request(version: A2aVersion, task: &str, id: u64) -> Vec<u8> {
    let method = match version {
        A2aVersion::V10 => "GetTask",
        A2aVersion::V03 => "tasks/get",
    };
    rpc(method, json!({ "id": task }), id)
}

fn cancel_request(version: A2aVersion, task: &str, id: u64) -> Vec<u8> {
    let method = match version {
        A2aVersion::V10 => "CancelTask",
        A2aVersion::V03 => "tasks/cancel",
    };
    rpc(method, json!({ "id": task }), id)
}

fn subscribe_request(version: A2aVersion, task: &str, id: u64) -> Vec<u8> {
    let method = match version {
        A2aVersion::V10 => "SubscribeToTask",
        A2aVersion::V03 => "tasks/resubscribe",
    };
    rpc(method, json!({ "id": task }), id)
}

fn rpc(method: &str, params: Value, id: u64) -> Vec<u8> {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
        .to_string()
        .into_bytes()
}

/// What is known of the task as events arrive.
struct Collector {
    version: A2aVersion,
    answer: Answer,
    /// A message is the whole answer.
    direct: bool,
    seen_final: bool,
    /// When the observer was last told something.
    last_note: Instant,
}

impl Collector {
    fn new(version: A2aVersion) -> Self {
        Self {
            version,
            answer: Answer {
                state: State::Unknown,
                task_id: None,
                context_id: None,
                message: Vec::new(),
                artifacts: Vec::new(),
                truncated: false,
            },
            direct: false,
            seen_final: false,
            last_note: Instant::now(),
        }
    }

    /// Takes in one result (a send's, a stream event or a task).
    fn take(&mut self, result: &Value) -> Result<(), ClientError> {
        let none = || ClientError::Protocol("an answer that is no task, message or event".into());
        match self.version {
            A2aVersion::V03 => match result.get("kind").and_then(Value::as_str) {
                Some("task") => self.task(result),
                Some("message") => self.message(result),
                Some("status-update") => self.status(result),
                Some("artifact-update") => self.artifact(result),
                _ => return Err(none()),
            },
            A2aVersion::V10 => {
                if let Some(task) = result.get("task") {
                    self.task(task);
                } else if let Some(message) = result.get("message") {
                    self.message(message);
                } else if let Some(update) = result.get("statusUpdate") {
                    self.status(update);
                } else if let Some(update) = result.get("artifactUpdate") {
                    self.artifact(update);
                } else if result.get("status").is_some() {
                    // GetTask answers with the task itself.
                    self.task(result);
                } else {
                    return Err(none());
                }
            }
        }
        Ok(())
    }

    fn ids(&mut self, value: &Value, task_key: &str) {
        if let Some(id) = value.get(task_key).and_then(Value::as_str) {
            self.answer.task_id = Some(id.to_owned());
        }
        if let Some(id) = value.get("contextId").and_then(Value::as_str) {
            self.answer.context_id = Some(id.to_owned());
        }
    }

    fn set_status(&mut self, status: &Value) {
        if let Some(state) = status.get("state").and_then(Value::as_str) {
            self.answer.state = State::parse(state);
            // A status message belongs to its status: a new status without
            // one leaves nothing of the last.
            self.answer.message.clear();
            if let Some(message) = status.get("message") {
                self.answer.message = self.parts(message.get("parts"));
            }
        }
        if self.answer.state.is_final() {
            self.seen_final = true;
        }
    }

    fn task(&mut self, task: &Value) {
        self.ids(task, "id");
        if let Some(artifacts) = task.get("artifacts").and_then(Value::as_array) {
            self.answer.artifacts.clear();
            for artifact in artifacts {
                self.artifact_body(artifact, false);
            }
        }
        if let Some(status) = task.get("status") {
            self.set_status(status);
        }
    }

    fn message(&mut self, message: &Value) {
        self.ids(message, "taskId");
        self.direct = true;
        self.answer.state = State::Completed;
        self.seen_final = true;
        self.answer.message.clear();
        self.answer.message = self.parts(message.get("parts"));
    }

    fn status(&mut self, update: &Value) {
        self.ids(update, "taskId");
        if let Some(status) = update.get("status") {
            self.set_status(status);
        }
        if update.get("final").and_then(Value::as_bool) == Some(true) {
            self.seen_final = true;
        }
    }

    fn artifact(&mut self, update: &Value) {
        self.ids(update, "taskId");
        let append = update.get("append").and_then(Value::as_bool) == Some(true);
        if let Some(artifact) = update.get("artifact") {
            self.artifact_body(artifact, append);
        }
    }

    fn artifact_body(&mut self, artifact: &Value, append: bool) {
        let id = artifact
            .get("artifactId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let name = artifact
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let position = self.answer.artifacts.iter().position(|a| a.id == id);
        // A replaced artifact's old parts no longer count against the limit.
        if let (Some(i), false) = (position, append) {
            self.answer.artifacts[i].parts.clear();
        }
        let parts = self.parts(artifact.get("parts"));
        match position {
            Some(i) if append => self.answer.artifacts[i].parts.extend(parts),
            Some(i) => {
                let existing = &mut self.answer.artifacts[i];
                existing.parts = parts;
                if name.is_some() {
                    existing.name = name;
                }
            }
            None => self.answer.artifacts.push(Artifact { id, name, parts }),
        }
    }

    /// What the answer holds now, against [`ANSWER_LIMIT`].
    fn spent(&self) -> usize {
        let cost = |part: &Part| match part {
            Part::Text(text) => text.len(),
            Part::Data(data) => data.to_string().len(),
            Part::File(File {
                content: FileContent::Bytes(bytes),
                ..
            }) => bytes.len(),
            Part::File(_) => 0,
        };
        self.answer.message.iter().map(cost).sum::<usize>()
            + self
                .answer
                .artifacts
                .iter()
                .flat_map(|a| &a.parts)
                .map(cost)
                .sum::<usize>()
    }

    /// Parts read from the agent's JSON, within what the answer has room for.
    fn parts(&mut self, parts: Option<&Value>) -> Vec<Part> {
        let mut out = Vec::new();
        let mut spent = self.spent();
        for part in parts.and_then(Value::as_array).into_iter().flatten() {
            let Some(part) = self.part(part) else {
                continue;
            };
            let room = ANSWER_LIMIT - spent;
            let part = match part {
                Part::Text(mut text) => {
                    if text.len() > room {
                        let mut end = room;
                        while !text.is_char_boundary(end) {
                            end -= 1;
                        }
                        text.truncate(end);
                        self.answer.truncated = true;
                    }
                    if text.is_empty() {
                        continue;
                    }
                    spent += text.len();
                    Part::Text(text)
                }
                other => {
                    let cost = match &other {
                        Part::Data(data) => data.to_string().len(),
                        Part::File(File {
                            content: FileContent::Bytes(bytes),
                            ..
                        }) => bytes.len(),
                        _ => 0,
                    };
                    if cost > room {
                        self.answer.truncated = true;
                        continue;
                    }
                    spent += cost;
                    other
                }
            };
            out.push(part);
        }
        out
    }

    fn part(&self, part: &Value) -> Option<Part> {
        let text = |v: &Value| v.as_str().map(str::to_owned);
        match self.version {
            A2aVersion::V03 => match part.get("kind").and_then(Value::as_str)? {
                "text" => part.get("text").and_then(text).map(Part::Text),
                "data" => part.get("data").cloned().map(Part::Data),
                "file" => {
                    let file = part.get("file")?;
                    let content = if let Some(uri) = file.get("uri").and_then(text) {
                        FileContent::Uri(uri)
                    } else {
                        FileContent::Bytes(decode(file.get("bytes")?.as_str()?)?)
                    };
                    Some(Part::File(File {
                        name: file.get("name").and_then(text),
                        media_type: file.get("mimeType").and_then(text),
                        content,
                    }))
                }
                _ => None,
            },
            A2aVersion::V10 => {
                if let Some(t) = part.get("text").and_then(text) {
                    return Some(Part::Text(t));
                }
                if let Some(data) = part.get("data") {
                    return Some(Part::Data(data.clone()));
                }
                let content = if let Some(uri) = part.get("url").and_then(text) {
                    FileContent::Uri(uri)
                } else {
                    FileContent::Bytes(decode(part.get("raw")?.as_str()?)?)
                };
                Some(Part::File(File {
                    name: part.get("filename").and_then(text),
                    media_type: part.get("mediaType").and_then(text),
                    content,
                }))
            }
        }
    }

    /// The task has nothing more to say, or waits for the person.
    fn settled(&self) -> bool {
        self.direct
            || self.seen_final
            || self.answer.state.is_final()
            || self.answer.state.is_interrupted()
    }

    /// A note for the person: the agent's words, or the state.
    fn note(&self) -> String {
        let text = self.answer.message.iter().find_map(|p| match p {
            Part::Text(t) => Some(t.as_str()),
            _ => None,
        });
        match text {
            Some(text) => text.chars().take(200).collect(),
            None => self.answer.state.name().to_owned(),
        }
    }
}

fn decode(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

/// Server-sent events from chunks of bytes.
#[derive(Default)]
struct Events {
    buffer: Vec<u8>,
}

impl Events {
    fn push(&mut self, bytes: &[u8]) -> Result<(), ClientError> {
        self.buffer.extend_from_slice(bytes);
        // An event's `data: ` and framing come on top of the JSON.
        if self.buffer.len() > EVENT_LIMIT + 1024 {
            return Err(ClientError::TooLarge);
        }
        Ok(())
    }

    /// The data of the next complete event, if one is in the buffer.
    fn next(&mut self) -> Result<Option<Vec<u8>>, ClientError> {
        loop {
            let Some((end, skip)) = find_blank_line(&self.buffer) else {
                return Ok(None);
            };
            let rest = self.buffer.split_off(end + skip);
            let mut block = std::mem::replace(&mut self.buffer, rest);
            block.truncate(end);
            let text = std::str::from_utf8(&block)
                .map_err(|_| ClientError::Protocol("an event isn't UTF-8".into()))?;
            let mut data: Option<String> = None;
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("data:") {
                    let rest = rest.strip_prefix(' ').unwrap_or(rest);
                    match &mut data {
                        Some(d) => {
                            d.push('\n');
                            d.push_str(rest);
                        }
                        None => data = Some(rest.to_owned()),
                    }
                }
            }
            if let Some(data) = data {
                return Ok(Some(data.into_bytes()));
            }
            // A comment or an event without data: nothing to read.
        }
    }
}

/// Where the first blank line is: the event's end and the blank line's size.
fn find_blank_line(buffer: &[u8]) -> Option<(usize, usize)> {
    (0..buffer.len()).find_map(|i| {
        let rest = &buffer[i..];
        if rest.starts_with(b"\r\n\r\n") {
            Some((i, 4))
        } else if rest.starts_with(b"\n\n") || rest.starts_with(b"\r\r") {
            Some((i, 2))
        } else {
            None
        }
    })
}

/// How the read of one reply ended.
enum Read {
    /// A plain JSON answer, read whole.
    Whole,
    /// A stream that ended, broke or fell silent until time ran out.
    Cut(String),
}

impl<T: Transport + ?Sized> Client<'_, T> {
    /// Asks the question and waits for the answer.
    pub async fn ask(
        &self,
        question: &Question<'_>,
        observer: &mut dyn Observer,
    ) -> Result<Outcome, ClientError> {
        let deadline = Instant::now() + self.settings.total;
        let mut collector = Collector::new(self.version);
        let mut ids = Ids::default();
        let id = ids.next();
        let reply = self.post(send_request(self.version, question, id)).await?;
        let read = self
            .read(reply, id, &mut collector, observer, deadline)
            .await?;
        self.follow(
            read,
            &mut collector,
            observer,
            &mut ids,
            deadline,
            self.settings.poll_first,
        )
        .await
    }

    /// Finds out how a task went, as `GetTask` tells (the `agent_result`
    /// tool). The first poll is at once.
    pub async fn fetch(
        &self,
        task_id: &str,
        context_id: Option<&str>,
        observer: &mut dyn Observer,
    ) -> Result<Outcome, ClientError> {
        let deadline = Instant::now() + self.settings.total;
        let mut collector = Collector::new(self.version);
        collector.answer.task_id = Some(task_id.to_owned());
        collector.answer.context_id = context_id.map(str::to_owned);
        let mut ids = Ids::default();
        // Nothing was subscribed to, so the first thing to do is poll.
        self.follow(
            Read::Whole,
            &mut collector,
            observer,
            &mut ids,
            deadline,
            Duration::ZERO,
        )
        .await
    }

    /// How a task is now, as one `GetTask` tells (an MCP `tasks/get`): `Done`
    /// when it ended or waits for the person, `StillWorking` otherwise.
    pub async fn peek(
        &self,
        task_id: &str,
        context_id: Option<&str>,
        observer: &mut dyn Observer,
    ) -> Result<Outcome, ClientError> {
        let deadline = Instant::now() + self.settings.total;
        let mut collector = Collector::new(self.version);
        collector.answer.task_id = Some(task_id.to_owned());
        collector.answer.context_id = context_id.map(str::to_owned);
        let mut ids = Ids::default();
        let id = ids.next();
        let reply = self.post(get_request(self.version, task_id, id)).await?;
        self.read(reply, id, &mut collector, observer, deadline)
            .await?;
        Ok(if collector.settled() {
            Outcome::Done(collector.answer)
        } else {
            Outcome::StillWorking {
                task_id: task_id.to_owned(),
                context_id: collector.answer.context_id,
            }
        })
    }

    /// Asks the agent to cancel a task (`CancelTask`), because the person
    /// asked for it. An agent that refuses is an [`ClientError::Rpc`].
    pub async fn cancel(
        &self,
        task_id: &str,
        observer: &mut dyn Observer,
    ) -> Result<(), ClientError> {
        let deadline = Instant::now() + self.settings.total;
        let mut collector = Collector::new(self.version);
        let mut ids = Ids::default();
        let id = ids.next();
        let reply = self.post(cancel_request(self.version, task_id, id)).await?;
        self.read(reply, id, &mut collector, observer, deadline)
            .await?;
        Ok(())
    }

    async fn post(&self, body: Vec<u8>) -> Result<Reply, ClientError> {
        self.transport.post(body).await.map_err(|f| match f {
            Failure::Refused(text) => ClientError::Refused(text),
            Failure::Unreachable(text) => ClientError::Unreachable(text),
        })
    }

    /// Once the first request has been read: waits for the end of the task,
    /// resubscribing once if a stream was cut, then polling.
    async fn follow(
        &self,
        first: Read,
        collector: &mut Collector,
        observer: &mut dyn Observer,
        ids: &mut Ids,
        deadline: Instant,
        first_wait: Duration,
    ) -> Result<Outcome, ClientError> {
        let mut resubscribed = false;
        let mut read = first;
        loop {
            if collector.settled() {
                return Ok(Outcome::Done(collector.answer.clone()));
            }
            let Some(task) = collector.answer.task_id.clone() else {
                let why = match &read {
                    Read::Cut(why) => format!("The connection to the agent ended ({why})"),
                    Read::Whole => "The agent's answer named no task".to_owned(),
                };
                return Err(ClientError::NoTask(format!(
                    "{why}. The question was sent once and isn't sent again, but its answer \
                     can't be fetched later"
                )));
            };
            if Instant::now() >= deadline {
                return Ok(Outcome::StillWorking {
                    task_id: task,
                    context_id: collector.answer.context_id.clone(),
                });
            }
            if matches!(read, Read::Cut(_)) && !resubscribed {
                resubscribed = true;
                let id = ids.next();
                match self.post(subscribe_request(self.version, &task, id)).await {
                    Ok(reply) => {
                        match self.read(reply, id, collector, observer, deadline).await {
                            Ok(next) => {
                                read = next;
                                continue;
                            }
                            Err(e @ (ClientError::Refused(_) | ClientError::Stopped(_))) => {
                                return Err(e);
                            }
                            // Polling finds out what is true.
                            Err(_) => {}
                        }
                    }
                    Err(e @ ClientError::Refused(_)) => return Err(e),
                    Err(_) => {}
                }
            }
            return self
                .poll(collector, observer, ids, deadline, &task, first_wait)
                .await;
        }
    }

    /// `GetTask` until the task is settled or time runs out.
    async fn poll(
        &self,
        collector: &mut Collector,
        observer: &mut dyn Observer,
        ids: &mut Ids,
        deadline: Instant,
        task: &str,
        first_wait: Duration,
    ) -> Result<Outcome, ClientError> {
        let mut wait = first_wait;
        loop {
            self.pause(wait, collector, observer, deadline).await;
            if Instant::now() >= deadline {
                return Ok(Outcome::StillWorking {
                    task_id: task.to_owned(),
                    context_id: collector.answer.context_id.clone(),
                });
            }
            let id = ids.next();
            let polled = match self.post(get_request(self.version, task, id)).await {
                Ok(reply) => self
                    .read(reply, id, collector, observer, deadline)
                    .await
                    .map(|_| ()),
                Err(e) => Err(e),
            };
            match polled {
                Ok(()) if collector.settled() => {
                    return Ok(Outcome::Done(collector.answer.clone()));
                }
                Ok(()) => {}
                Err(e) if permanent(&e) => return Err(e),
                // A poll that failed is tried again.
                Err(_) => {}
            }
            wait = if wait.is_zero() {
                self.settings.poll_first
            } else {
                (wait * 2).min(self.settings.poll_max)
            };
        }
    }

    /// Waits, telling the observer something at least every
    /// `progress_every`, and not past the deadline.
    async fn pause(
        &self,
        wait: Duration,
        collector: &mut Collector,
        observer: &mut dyn Observer,
        deadline: Instant,
    ) {
        let until = (Instant::now() + wait).min(deadline);
        loop {
            let now = Instant::now();
            if now >= until {
                return;
            }
            let beat = collector.last_note + self.settings.progress_every;
            if now >= beat {
                observer.progress(&collector.note()).await;
                collector.last_note = now;
                continue;
            }
            tokio::time::sleep_until(until.min(beat)).await;
        }
    }

    /// Reads one reply: a JSON answer, or events until the stream ends.
    async fn read(
        &self,
        mut reply: Reply,
        id: u64,
        collector: &mut Collector,
        observer: &mut dyn Observer,
        deadline: Instant,
    ) -> Result<Read, ClientError> {
        if reply.status != 200 {
            return Err(ClientError::Unreachable(format!(
                "the agent answered with status {}",
                reply.status
            )));
        }
        let mut events = Events::default();
        let mut whole: Vec<u8> = Vec::new();
        loop {
            let stop = (collector.last_note + self.settings.progress_every).min(deadline);
            let chunk = match tokio::time::timeout_at(stop, reply.body.chunk()).await {
                Err(_) => {
                    let now = Instant::now();
                    if now >= deadline {
                        return Ok(Read::Cut("it stopped answering".into()));
                    }
                    observer.progress(&collector.note()).await;
                    collector.last_note = now;
                    continue;
                }
                Ok(Ok(chunk)) => chunk,
                Ok(Err(why)) => return Ok(Read::Cut(why)),
            };
            if reply.events {
                if let Some(chunk) = &chunk {
                    events.push(chunk)?;
                }
                while let Some(data) = events.next()? {
                    self.take(&data, id, collector, observer).await?;
                }
                if chunk.is_none() {
                    return Ok(Read::Cut("the stream ended".into()));
                }
            } else {
                match chunk {
                    Some(chunk) => {
                        whole.extend_from_slice(&chunk);
                        if whole.len() > EVENT_LIMIT {
                            return Err(ClientError::TooLarge);
                        }
                    }
                    None => {
                        self.take(&whole, id, collector, observer).await?;
                        return Ok(Read::Whole);
                    }
                }
            }
        }
    }

    /// One JSON-RPC response: an error, or a result to take in.
    async fn take(
        &self,
        data: &[u8],
        id: u64,
        collector: &mut Collector,
        observer: &mut dyn Observer,
    ) -> Result<(), ClientError> {
        if data.len() > EVENT_LIMIT {
            return Err(ClientError::TooLarge);
        }
        let value: Value = serde_json::from_slice(data)
            .map_err(|_| ClientError::Protocol("an answer that isn't JSON".into()))?;
        if value.get("id") != Some(&json!(id)) {
            return Err(ClientError::Protocol(
                "an answer for another request".into(),
            ));
        }
        if let Some(error) = value.get("error") {
            return Err(ClientError::Rpc {
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("an error")
                    .to_owned(),
            });
        }
        let Some(result) = value.get("result") else {
            return Err(ClientError::Protocol("an answer with no result".into()));
        };
        observer
            .answer(&value)
            .await
            .map_err(ClientError::Stopped)?;
        let before = (collector.answer.state, collector.answer.message.clone());
        collector.take(result)?;
        let after = (collector.answer.state, &collector.answer.message);
        if before.0 != after.0 || &before.1 != after.1 || before.0 == State::Unknown {
            observer.progress(&collector.note()).await;
            collector.last_note = Instant::now();
        }
        Ok(())
    }
}

/// Retrying can't help.
pub fn permanent(error: &ClientError) -> bool {
    match error {
        // Only a client error says the task or the request is wrong; a
        // server error, a timeout or a broken connection may pass.
        ClientError::Unreachable(text) => text
            .strip_prefix("the agent answered with status ")
            .and_then(|s| s.parse::<u16>().ok())
            .is_some_and(|status| (400..500).contains(&status) && status != 408 && status != 429),
        ClientError::Refused(_)
        | ClientError::Rpc { .. }
        | ClientError::Protocol(_)
        | ClientError::TooLarge
        | ClientError::Stopped(_)
        | ClientError::NoTask(_) => true,
    }
}

#[derive(Default)]
struct Ids {
    last: u64,
}

impl Ids {
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }
}
