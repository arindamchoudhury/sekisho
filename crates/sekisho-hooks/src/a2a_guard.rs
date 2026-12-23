//! What the stream guard does for an A2A route (D290).
//!
//! The route sends `ext_proc` the request headers and each chunk of the
//! answer (`responseBodyMode: fullDuplexStreamed`). The guard reads the
//! answer to learn which task and context IDs the agent names, and records
//! them as the caller's **before** it releases the bytes that name them, so a
//! `GetTask` can never get ahead of the recording. A JSON answer is held
//! whole; an event stream is held one event at a time. An ID that is
//! someone else's, an answer too large to read, or a store that can't be
//! written ends the answer, and nothing that names an unowned ID reaches the
//! client.
//!
//! The stream also ends when the agent stops being listed or callable (a
//! quarantine, a changed card) or its interface changes, or when the caller
//! no longer holds Call on the Sekisho agent the entry is the address of.

use sekisho_a2a::rules::A2aVersion;
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_proto::ext_proc::body_mutation::Mutation;
use sekisho_proto::ext_proc::processing_request::Request as Message;
use sekisho_proto::ext_proc::processing_response::Response as Answer;
use sekisho_proto::ext_proc::{
    BodyMutation, BodyResponse, CommonResponse, HttpBody, HttpHeaders, ProcessingResponse,
    StreamedBodyResponse,
};
use sekisho_store::{EnvAgent, Store};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::a2a::remember_ids;
use crate::cache::AuthCache;
use crate::extproc::{Cut, answer, header, immediate};
use crate::mcp_guard::Caller;

/// The most of one JSON answer that is held to be read.
const MOST_HELD: usize = 8 * 1024 * 1024;
/// The most of one event that is held to be read.
const MOST_EVENT: usize = 4 * 1024 * 1024;

/// What the stream does with each chunk of the answer.
enum Mode {
    /// Before the answer's headers.
    Waiting,
    /// Not JSON or an event stream: nothing in it names an ID.
    Passthrough,
    /// Held whole, then read.
    Json(Vec<u8>),
    /// Read an event at a time.
    Events(Vec<u8>),
}

/// What to send back for one message.
pub enum Step {
    Send(ProcessingResponse),
    /// Send it and end the stream.
    Last(ProcessingResponse),
}

/// One call to an agent, as the guard sees it.
pub struct A2aStream {
    env: EnvName,
    agent: EnvAgent,
    version: A2aVersion,
    user: Uuid,
    /// The key the call came in with, whose limits apply for as long as the
    /// stream runs (D337).
    key: Option<EnvKeyId>,
    mode: Mode,
}

impl A2aStream {
    /// `agent` is the one the request was let in for, with an interface.
    pub fn new(
        env: EnvName,
        agent: EnvAgent,
        version: A2aVersion,
        user: Uuid,
        key: Option<EnvKeyId>,
    ) -> Self {
        Self {
            env,
            agent,
            version,
            user,
            key,
            mode: Mode::Waiting,
        }
    }

    /// Why the stream may not go on, if it may not: the agent is no longer
    /// listed, is no longer called the way it was, or the caller no longer
    /// holds Call on the agent the entry is the address of (D341). The
    /// key's own list of agents (D337) is judged too.
    pub(crate) fn ended(&self, cache: &AuthCache) -> Option<Cut> {
        let cut = |quarantined| Cut {
            reason: "agent_removed",
            quarantined,
        };
        let current = match cache.a2a_agent_or_held(&self.env, &self.agent.target) {
            Ok(current) => current,
            Err(quarantined) => return Some(cut(quarantined)),
        };
        let same = current.entry_id == self.agent.entry_id
            && current
                .callable()
                .is_some_and(|i| i.version == self.version);
        // The caller lost Call on the agent the entry is the address of
        // (D341), or the link was made after the call began.
        let caller = Caller {
            user: self.user,
            key: self.key.clone(),
        };
        (!(same && cache.may_call(&caller, &current))).then(|| cut(false))
    }

    pub async fn handle(&mut self, store: &Store, now: OffsetDateTime, message: Message) -> Step {
        match message {
            Message::ResponseHeaders(headers) => {
                // The route asks for no encoding, but an agent (or a proxy
                // in front of it) may compress anyway. Nothing could be read
                // in such an answer, so no ID in it would be recorded.
                if is_encoded(&headers) {
                    return Step::Last(failed("encoded_answer"));
                }
                self.mode = mode_of(&headers);
                Step::Send(answer(Message::ResponseHeaders(headers)))
            }
            Message::ResponseBody(body) => self.body(store, now, body).await,
            other => Step::Send(answer(other)),
        }
    }

    async fn body(&mut self, store: &Store, now: OffsetDateTime, body: HttpBody) -> Step {
        let end = body.end_of_stream;
        let released = match &mut self.mode {
            Mode::Waiting | Mode::Passthrough => body.body,
            Mode::Json(held) => {
                held.extend_from_slice(&body.body);
                if held.len() > MOST_HELD {
                    return Step::Last(failed("too_large"));
                }
                if !end {
                    Vec::new()
                } else {
                    let all = std::mem::take(held);
                    if let Err(reason) = self.record(store, now, &all).await {
                        return Step::Last(failed(reason));
                    }
                    all
                }
            }
            Mode::Events(held) => {
                held.extend_from_slice(&body.body);
                let mut ready = Vec::new();
                let mut taken: Vec<Vec<u8>> = Vec::new();
                while let Some(event) = next_event(held) {
                    taken.push(event);
                }
                if end && !held.is_empty() {
                    taken.push(std::mem::take(held));
                }
                if held.len() > MOST_EVENT {
                    return Step::Last(failed("too_large"));
                }
                for event in taken {
                    if let Err(reason) = self.record_event(store, now, &event).await {
                        return Step::Last(failed(reason));
                    }
                    ready.extend_from_slice(&event);
                }
                ready
            }
        };
        Step::Send(ProcessingResponse {
            response: Some(Answer::ResponseBody(BodyResponse {
                response: Some(CommonResponse {
                    body_mutation: Some(BodyMutation {
                        mutation: Some(Mutation::StreamedResponse(StreamedBodyResponse {
                            body: released,
                            end_of_stream: end,
                        })),
                    }),
                    ..Default::default()
                }),
            })),
            ..Default::default()
        })
    }

    async fn record(
        &self,
        store: &Store,
        now: OffsetDateTime,
        answer: &[u8],
    ) -> Result<(), &'static str> {
        // An empty answer names nothing. One that says it is JSON and isn't
        // can't be read, so an ID in it could not be recorded as the
        // caller's: the answer ends rather than leaving them unable to use it.
        if answer.iter().all(u8::is_ascii_whitespace) {
            return Ok(());
        }
        let Ok(value) = serde_json::from_slice::<Value>(answer) else {
            return Err("unreadable_answer");
        };
        self.remember(store, now, &value).await
    }

    async fn record_event(
        &self,
        store: &Store,
        now: OffsetDateTime,
        event: &[u8],
    ) -> Result<(), &'static str> {
        let Some(data) = event_data(event) else {
            return Ok(());
        };
        let Ok(value) = serde_json::from_str::<Value>(&data) else {
            return Ok(());
        };
        self.remember(store, now, &value).await
    }

    async fn remember(
        &self,
        store: &Store,
        now: OffsetDateTime,
        value: &Value,
    ) -> Result<(), &'static str> {
        remember_ids(
            store,
            &self.agent,
            &self.env,
            self.user,
            self.version,
            value,
            now,
        )
        .await
        .map(|_| ())
        .map_err(|error| {
            tracing::warn!(%error, "recording an agent's task IDs failed; ending the answer");
            "unrecorded_ids"
        })
    }
}

/// Whether the answer says it is compressed or otherwise encoded.
fn is_encoded(headers: &HttpHeaders) -> bool {
    header(headers, "content-encoding")
        .is_some_and(|v| !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("identity"))
}

fn mode_of(headers: &HttpHeaders) -> Mode {
    let content_type = header(headers, "content-type").unwrap_or_default();
    let content_type = content_type.to_ascii_lowercase();
    if content_type.starts_with("text/event-stream") {
        Mode::Events(Vec::new())
    } else if content_type.starts_with("application/json") || content_type.contains("+json") {
        Mode::Json(Vec::new())
    } else {
        Mode::Passthrough
    }
}

/// The first complete event of `held`, up to and including its blank line,
/// taken out of it.
fn next_event(held: &mut Vec<u8>) -> Option<Vec<u8>> {
    let mut best: Option<usize> = None;
    for delimiter in [&b"\r\n\r\n"[..], b"\n\n", b"\r\r"] {
        if let Some(at) = held
            .windows(delimiter.len())
            .position(|window| window == delimiter)
        {
            let end = at + delimiter.len();
            best = Some(best.map_or(end, |b| b.min(end)));
        }
    }
    let end = best?;
    Some(held.drain(..end).collect())
}

/// The `data` of an event, its lines joined, as text.
fn event_data(event: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(event).ok()?;
    let lines: Vec<&str> = text
        .split(['\n', '\r'])
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|data| data.strip_prefix(' ').unwrap_or(data))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn failed(reason: &'static str) -> ProcessingResponse {
    immediate(502, "bad_gateway", reason)
}
