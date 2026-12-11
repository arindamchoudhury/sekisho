//! The bridge's side of MCP's Streamable HTTP transport (2025-11-25): one
//! POST per message, a GET stream for what the server sends unasked, and a
//! DELETE to end the session. Redirects are answers, never followed.

use http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderName, HeaderValue, USER_AGENT};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;

use super::sse::{Event, Parser, SseError};
use crate::adapters::Tool;
use crate::config::ServerUrl;
use crate::output::CliError;
use crate::server::{Https, connector};

pub(crate) const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");
const VERSION: HeaderName = HeaderName::from_static("mcp-protocol-version");

/// The most a JSON answer, or one event, may hold.
pub(crate) const ANSWER_LIMIT: usize = 64 << 20;
/// The most of an error answer that is read.
const ERROR_LIMIT: usize = 64 << 10;

/// The endpoint and how requests reach it.
pub(crate) struct Http {
    endpoint: ServerUrl,
    client: Client<Https, Full<Bytes>>,
    user_agent: HeaderValue,
    tool: Option<HeaderValue>,
}

/// What a request carries besides its body.
pub(crate) struct Sent<'a> {
    pub token: &'a str,
    pub session: Option<&'a str>,
    pub version: Option<&'a str>,
}

/// An answer, as far as the bridge cares.
pub(crate) enum Answer {
    /// `200` with one JSON message (or, from an old server, an array).
    Json(Bytes),
    /// `200` with an event stream.
    Stream(Stream),
    /// `202`: taken, nothing to say.
    Accepted,
    /// Anything else: the status, the session ID it named, and the start of
    /// its body.
    Other(StatusCode, Bytes),
}

/// Why a request got no answer.
pub(crate) enum Failed {
    /// No connection was made: the request wasn't sent.
    NotSent(String),
    /// It may have reached the server.
    Lost(String),
}

/// An event stream being read.
pub(crate) struct Stream {
    body: Incoming,
    parser: Parser,
    pending: std::collections::VecDeque<Event>,
}

/// Why a stream stopped.
pub(crate) enum Ended {
    /// The server closed it.
    Closed,
    /// It broke, or sent more than the bridge reads.
    Broken(String),
}

impl Stream {
    /// The next event, or why there is none.
    pub(crate) async fn next(&mut self) -> Result<Event, Ended> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Ok(event);
            }
            match self.body.frame().await {
                None => return Err(Ended::Closed),
                Some(Err(e)) => return Err(Ended::Broken(e.to_string())),
                Some(Ok(frame)) => {
                    if let Some(data) = frame.data_ref() {
                        match self.parser.feed(data) {
                            Ok(events) => self.pending.extend(events),
                            Err(SseError::TooLarge) => {
                                return Err(Ended::Broken(format!(
                                    "an event larger than {} MiB",
                                    ANSWER_LIMIT >> 20
                                )));
                            }
                        }
                    }
                }
            }
        }
    }

    /// The last `retry` the stream asked for, in milliseconds.
    pub(crate) fn retry(&self) -> Option<u64> {
        self.parser.retry
    }
}

fn is(headers: &http::HeaderMap, media_type: &str) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case(media_type))
}

/// Reads at most `limit` bytes of a body; `None` when it is larger or
/// breaks.
async fn read(mut body: Incoming, limit: usize) -> Option<Bytes> {
    let mut all = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.ok()?;
        if let Some(data) = frame.data_ref() {
            if all.len() + data.len() > limit {
                return None;
            }
            all.extend_from_slice(data);
        }
    }
    Some(Bytes::from(all))
}

impl Http {
    pub(crate) fn new(endpoint: ServerUrl, tool: Option<Tool>) -> Result<Self, CliError> {
        Ok(Self {
            endpoint,
            client: Client::builder(TokioExecutor::new()).build(connector()?),
            user_agent: HeaderValue::from_str(&format!("sekisho/{}", env!("CARGO_PKG_VERSION")))
                .expect("a valid header"),
            tool: tool.map(|t| HeaderValue::from_static(t.as_str())),
        })
    }

    pub(crate) fn endpoint(&self) -> &ServerUrl {
        &self.endpoint
    }

    fn request(
        &self,
        method: Method,
        sent: &Sent<'_>,
        accept: &'static str,
    ) -> http::request::Builder {
        let mut builder = Request::builder()
            .method(method)
            .uri(self.endpoint.key())
            .header(USER_AGENT, self.user_agent.clone())
            .header(ACCEPT, accept)
            .header(AUTHORIZATION, format!("Bearer {}", sent.token));
        if let Some(session) = sent.session {
            builder = builder.header(SESSION, session);
        }
        if let Some(version) = sent.version {
            builder = builder.header(VERSION, version);
        }
        if let Some(tool) = &self.tool {
            builder = builder.header(sekisho_core::TOOL_HEADER, tool.clone());
        }
        builder
    }

    async fn send(
        &self,
        request: Request<Full<Bytes>>,
    ) -> Result<http::Response<Incoming>, Failed> {
        self.client.request(request).await.map_err(|e| {
            let why = crate::server::describe(&e);
            if e.is_connect() {
                Failed::NotSent(why)
            } else {
                Failed::Lost(why)
            }
        })
    }

    async fn answer(
        response: http::Response<Incoming>,
    ) -> Result<(Answer, Option<String>), Failed> {
        let status = response.status();
        let session = response
            .headers()
            .get(SESSION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let headers = response.headers().clone();
        let body = response.into_body();
        let answer = match status {
            StatusCode::OK if is(&headers, "text/event-stream") => Answer::Stream(Stream {
                body,
                parser: Parser::new(ANSWER_LIMIT),
                pending: Default::default(),
            }),
            StatusCode::OK if is(&headers, "application/json") => {
                match read(body, ANSWER_LIMIT).await {
                    Some(bytes) => Answer::Json(bytes),
                    None => {
                        return Err(Failed::Lost(
                            "the answer broke off, or was too large".to_owned(),
                        ));
                    }
                }
            }
            StatusCode::ACCEPTED => Answer::Accepted,
            status => Answer::Other(status, read(body, ERROR_LIMIT).await.unwrap_or_default()),
        };
        Ok((answer, session))
    }

    /// POSTs one message.
    pub(crate) async fn post(
        &self,
        sent: &Sent<'_>,
        message: Bytes,
    ) -> Result<(Answer, Option<String>), Failed> {
        let request = self
            .request(Method::POST, sent, "application/json, text/event-stream")
            .header(CONTENT_TYPE, "application/json")
            .body(Full::new(message))
            .map_err(|e| Failed::NotSent(e.to_string()))?;
        Self::answer(self.send(request).await?).await
    }

    /// Opens the GET stream.
    pub(crate) async fn get(&self, sent: &Sent<'_>) -> Result<Answer, Failed> {
        let request = self
            .request(Method::GET, sent, "text/event-stream")
            .body(Full::new(Bytes::new()))
            .map_err(|e| Failed::NotSent(e.to_string()))?;
        Ok(Self::answer(self.send(request).await?).await?.0)
    }

    /// Ends the session; its answer doesn't matter.
    pub(crate) async fn delete(&self, sent: &Sent<'_>) {
        let Ok(request) = self
            .request(Method::DELETE, sent, "application/json, text/event-stream")
            .body(Full::new(Bytes::new()))
        else {
            return;
        };
        let _ = self.send(request).await;
    }
}
