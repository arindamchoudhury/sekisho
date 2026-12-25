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
//! client. So does an answer, or an event, that can't be read or could be
//! read in two ways, and a redirect, which a client could follow past the
//! gateway.
//!
//! The stream also ends when the agent stops being listed or callable (a
//! quarantine, a changed card) or its interface changes, or when the caller
//! no longer holds Call on the Sekisho agent the entry is the address of.
//!
//! How the call ended is recorded when the stream ends, however it ends
//! ([`AgentCallEnd`]).

use sekisho_a2a::rules::{A2aVersion, parse_answer};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_proto::ext_proc::processing_request::Request as Message;
use sekisho_proto::ext_proc::{HttpBody, ProcessingResponse};
use sekisho_store::{EnvAgent, Store};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::a2a::{NotRemembered, remember_ids};
use crate::cache::AuthCache;
use crate::calls::AgentCallEnd;
use crate::elicitation::{Events, decoded};
use crate::extproc::{
    Cut, Step, answer, content_type, header, immediate, is_encoded, is_redirect, streamed,
};
use crate::mcp_guard::Caller;

/// The most of one JSON answer that is held to be read.
const MOST_HELD: usize = 8 * 1024 * 1024;

/// What the stream does with each chunk of the answer.
enum Mode {
    /// Before the answer's headers.
    Waiting,
    /// Not JSON or an event stream: nothing in it names an ID.
    Passthrough,
    /// Held whole, then read.
    Json(Vec<u8>),
    /// Read an event at a time.
    Events(Events),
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

    /// What the guard answers to `message`. `end` learns how the call goes,
    /// where its end is recorded.
    pub async fn handle(
        &mut self,
        store: &Store,
        now: OffsetDateTime,
        message: Message,
        end: Option<&mut AgentCallEnd>,
    ) -> Step {
        let mut whole = false;
        let mut status = None;
        match &message {
            Message::ResponseHeaders(headers) => {
                status = header(headers, ":status").and_then(|s| s.parse().ok());
                whole = headers.end_of_stream;
            }
            Message::ResponseBody(body) => whole = body.end_of_stream,
            Message::ResponseTrailers(_) => whole = true,
            _ => {}
        }
        let step = self.answer(store, now, message).await;
        if let Some(end) = end {
            if let Some(status) = status {
                end.answered(status);
            }
            if whole && !step.is_last() {
                end.whole();
            }
        }
        step
    }

    async fn answer(&mut self, store: &Store, now: OffsetDateTime, message: Message) -> Step {
        match message {
            Message::ResponseHeaders(headers) => {
                if is_redirect(&headers) {
                    return Step::last(failed("redirect"));
                }
                // The route asks for no encoding, but an agent (or a proxy
                // in front of it) may compress anyway. Nothing could be read
                // in such an answer, so no ID in it would be recorded.
                if is_encoded(&headers) {
                    return Step::last(failed("encoded_answer"));
                }
                let Some(content_type) = content_type(&headers) else {
                    return Step::last(failed("unreadable_answer"));
                };
                self.mode = mode_of(&content_type);
                Step::send(answer(Message::ResponseHeaders(headers)))
            }
            Message::ResponseBody(body) => {
                let HttpBody {
                    body,
                    end_of_stream: end,
                } = body;
                match self.body(store, now, body, end).await {
                    Ok(ready) => Step::send(streamed(ready, end)),
                    Err((ready, reason)) => Step::last(failed(reason)).after(ready),
                }
            }
            // A body that trailers follow never said that it ended: what is
            // held of it goes before them.
            Message::ResponseTrailers(trailers) => {
                match self.body(store, now, Vec::new(), true).await {
                    Ok(ready) => {
                        Step::send(answer(Message::ResponseTrailers(trailers))).after(ready)
                    }
                    Err((ready, reason)) => Step::last(failed(reason)).after(ready),
                }
            }
            other => Step::send(answer(other)),
        }
    }

    /// What of the answer may go on now that `chunk` has arrived. Or why the
    /// answer ends here, after what may still go on.
    async fn body(
        &mut self,
        store: &Store,
        now: OffsetDateTime,
        chunk: Vec<u8>,
        end: bool,
    ) -> Result<Vec<u8>, (Vec<u8>, &'static str)> {
        match &mut self.mode {
            Mode::Waiting | Mode::Passthrough => Ok(chunk),
            Mode::Json(held) => {
                held.extend_from_slice(&chunk);
                if held.len() > MOST_HELD {
                    return Err((Vec::new(), "too_large"));
                }
                if !end {
                    return Ok(Vec::new());
                }
                let all = std::mem::take(held);
                match self.record(store, now, &all).await {
                    Ok(()) => Ok(all),
                    Err(reason) => Err((Vec::new(), reason)),
                }
            }
            Mode::Events(events) => {
                let mut taken = events.push(&chunk);
                let too_large = events.too_large();
                if end {
                    taken.extend(events.finish());
                }
                let mut ready = Vec::new();
                for event in taken {
                    // An event with no data names nothing. The rest is read
                    // as a JSON answer is.
                    if let Some(data) = &event.data
                        && let Err(reason) = self.record(store, now, data.as_bytes()).await
                    {
                        return Err((ready, reason));
                    }
                    ready.extend_from_slice(&event.raw);
                }
                if too_large {
                    return Err((ready, "too_large"));
                }
                Ok(ready)
            }
        }
    }

    async fn record(
        &self,
        store: &Store,
        now: OffsetDateTime,
        answer: &[u8],
    ) -> Result<(), &'static str> {
        // An empty answer names nothing. One that says it is JSON and isn't,
        // or that repeats a key or is an array, can't be read for certain, so
        // an ID in it could not be recorded as the caller's: the answer ends
        // rather than leaving them unable to use it, or leaving a context for
        // another caller to name first.
        let answer = decoded(answer);
        if answer.trim().is_empty() {
            return Ok(());
        }
        let Ok(value) = parse_answer(answer.trim().as_bytes()) else {
            return Err("unreadable_answer");
        };
        self.remember(store, now, &value).await
    }

    async fn remember(
        &self,
        store: &Store,
        now: OffsetDateTime,
        value: &Value,
    ) -> Result<(), &'static str> {
        remember_ids(store, &self.agent, &self.env, self.user, value, now)
            .await
            .map(|_| ())
            .map_err(|error| {
                tracing::warn!(%error, "recording an agent's task IDs failed; ending the answer");
                match error {
                    NotRemembered::TooMany => "unreadable_answer",
                    NotRemembered::Store(_) => "unrecorded_ids",
                }
            })
    }
}

fn mode_of(content_type: &str) -> Mode {
    if content_type.starts_with("text/event-stream") {
        Mode::Events(Events::default())
    } else if content_type.is_empty()
        || content_type
            .split(';')
            .next()
            .is_some_and(|name| name.contains("json"))
    {
        // `text/json` and the like too, and one with no type: a client reads
        // it as the JSON it expects.
        Mode::Json(Vec::new())
    } else {
        Mode::Passthrough
    }
}

fn failed(reason: &'static str) -> ProcessingResponse {
    immediate(502, "bad_gateway", reason)
}
