//! What the guard does for an MCP route (D262–D264, D291, D293, D295).
//!
//! The public MCP route sends `ext_proc` the request headers and body (the
//! body whole, `requestBodyMode: buffered`) and each chunk of the response
//! (`responseBodyMode: fullDuplexStreamed`). Here that is used to:
//!
//! - tie each session ID to the person who started the session
//!   ([`crate::session_binding`]);
//! - end a stream when its credential ends, or when a server it began with
//!   or a call is to is no longer listed (a quarantine);
//! - answer a server's 401 or 403, and a failed token exchange, with a tool
//!   error that tells the person what to do, never with what the server or
//!   agentgateway said;
//! - keep URL-mode elicitation from reaching the client or the server
//!   ([`crate::elicitation`]), nor an answer that can't be read, nor a
//!   redirect, which a client could follow past the gateway;
//! - record each `tools/call` once, when its stream ends (D365, D373): what
//!   the server said, whatever the client was told.

use std::sync::Arc;
use std::time::Instant;

use sekisho_core::OWN_MCP_SERVER;
use sekisho_core::audit::{EnvRef, Outcome, Target};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::names::EnvName;
use sekisho_core::subject_token::SubjectKey;
use sekisho_proto::common::{HeaderValue, HeaderValueOption, HttpStatus};
use sekisho_proto::ext_proc::body_mutation::Mutation;
use sekisho_proto::ext_proc::processing_request::Request as Message;
use sekisho_proto::ext_proc::processing_response::Response as Answer;
use sekisho_proto::ext_proc::{
    BodyMutation, BodyResponse, CommonResponse, HeaderMutation, HeadersResponse, HttpBody,
    HttpHeaders, ImmediateResponse, ProcessingResponse, TrailersResponse,
};
use sekisho_store::audit::{AuditWriter, CallKind, ToolCall, mcp_outcome};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use url::Url;
use uuid::Uuid;

use crate::authz::QUARANTINED;
use crate::cache::{AuthCache, ToolReach};
use crate::calls::{CallOrigin, Clock, elapsed_ms};
use crate::elicitation::{
    Events, Fields, MOST_READ, asks_for_url, decoded, is_notice, is_other_text, says_other_charset,
    trimmed, without_url_mode,
};
use crate::extproc::{Cut, Step, content_type, immediate, is_encoded, is_redirect, streamed};
use crate::session_binding::{bind, unbind};

/// Who is calling: a person, with the key they used, if they used one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub user: Uuid,
    /// A key gets a message only, never a link: it can't sign in.
    pub key: Option<EnvKeyId>,
}

/// What a person is told in a tool error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolMessage {
    pub text: String,
    /// Where they can fix it, for a person who can.
    pub connect_url: Option<Url>,
}

/// What Sekisho does about a server's refusal. Implemented where the
/// connections are (`sekisho-mcp`).
#[tonic::async_trait]
pub trait UpstreamRefusals: Send + Sync {
    /// A call to `target` came back as `status`: 401 or 403 with the server's
    /// `www_authenticate`, or one of agentgateway's own failures (400, 500,
    /// 502) that a missing or unusable connection can cause.
    async fn refused(
        &self,
        caller: &Caller,
        env: &EnvName,
        target: &str,
        status: u16,
        www_authenticate: Option<&str>,
    ) -> ToolMessage;

    /// `target` asked for a URL to be opened, which Sekisho doesn't allow.
    async fn url_elicitation(&self, caller: &Caller, env: &EnvName, target: &str) -> ToolMessage;
}

/// What the guard needs for MCP routes.
#[derive(Clone)]
pub struct McpGuard {
    /// Derives the key that binds session IDs.
    pub subject_key: SubjectKey,
    pub refusals: Arc<dyn UpstreamRefusals>,
}

/// What a person is told where no server can be named, or its answer isn't
/// usable.
const REFUSED: &str = "An MCP server refused this request. Ask an admin to check the server.";
const FAILED: &str = "Sekisho couldn't get an answer from the MCP server. Try again, and ask an \
                      admin if it keeps failing.";
const NO_URLS: &str = "An MCP server asked you to open a web page, which Sekisho doesn't allow. \
                       Ask an admin.";
/// JSON-RPC's internal error.
const INTERNAL_ERROR: i32 = -32603;
const INVALID_REQUEST: i32 = -32600;
/// The first protocol where each request carries what the client can do.
const NEW_PROTOCOL: &str = "2026-07-28";
/// The request that calls a tool.
const TOOLS_CALL: &str = "tools/call";
/// The pinned agentgateway's own words, exactly as it writes them (v1.8.1,
/// `mcp/handler.rs`, `mcp/mod.rs` and `proxy/mod.rs`): the only thing that
/// tells its errors from a server's. Check them on every version bump. They
/// also need `AGENTGATEWAY_UNSAFE_EXPOSE_ERROR_DETAILS` to be off, as it is
/// unless someone sets it to `true`: it adds the cause to `SEND_FAILED` and to
/// `backend authentication failed`, which then no longer match, and the call
/// is recorded as a failure with the gateway's status as the server's. The
/// first two are errors -32603 that end a 200 the server did begin, when its
/// stream breaks off or can't be read, and when it asks the client for
/// something the newer protocol doesn't allow in a stream.
const STREAM_FAILED: &str = "upstream stream failed";
const NO_DIRECT_REQUESTS: &str = "gateway cannot route direct server-to-client requests; return \
                                  an input_required result instead";
/// Error -32603 with status 500: no usable answer came. The server is down or
/// too slow, broke the connection, or answered 2xx with what is no answer. A
/// server's own error status is passed on as it is, never as this.
const SEND_FAILED: &str = "failed to send message";
/// Plain text, with no charset named: no token could be had for the server,
/// and so no server was asked. By status.
const NO_TOKEN: [(u16, &str); 3] = [
    (400, "invalid request"),
    (500, "backend authentication failed"),
    (502, "backend authentication failed"),
];
/// Plain text too, with 404: the gateway knows no such session.
const NO_SESSION: &str = "session not found";
/// Why a stream ended when a server it needs is no longer listed.
const SERVER_REMOVED: &str = "server_removed";

/// Which protocol a request speaks, from its `mcp-protocol-version`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Era {
    /// 2025-11-25 and before, and a request that doesn't say.
    Old,
    /// 2026-07-28.
    New,
}

impl Era {
    fn of(version: Option<&str>) -> Self {
        if version == Some(NEW_PROTOCOL) {
            Era::New
        } else {
            Era::Old
        }
    }
}

/// What a request says that matters here.
#[derive(Debug, Default)]
struct Call {
    method: Option<String>,
    /// As written. `None` where there is none or it isn't a string or a
    /// number: nothing can be answered to it in JSON.
    id: Option<Box<RawValue>>,
    /// The server the request is for, by its name's first part.
    target: Option<String>,
    /// The target, if it was listed when the request came: a call to it ends
    /// when it is no longer.
    watched: Option<String>,
    /// Of a `tools/call`: the tool, by its server's own name for it.
    tool: Option<String>,
}

#[derive(Deserialize)]
struct Envelope {
    method: Option<String>,
    id: Option<Box<RawValue>>,
    /// Read key by key: a method takes only some of them, and the gateway
    /// ignores the rest whatever they hold.
    params: Option<Fields>,
}

/// What a completion is for, shaped as the gateway reads it: it takes the
/// type by name or by number, and the whole as an array.
#[derive(Deserialize)]
#[serde(tag = "type")]
enum Reference {
    // The order gives each its number.
    #[serde(rename = "ref/resource")]
    Resource { uri: String },
    #[serde(rename = "ref/prompt")]
    Prompt {
        name: String,
        /// An array names it too, though nothing here reads it.
        #[serde(rename = "title")]
        _title: Option<IgnoredAny>,
    },
}

/// The gateway reads the reference from a buffered copy of the message, where
/// a number names the type as well. `serde_json` alone takes only the name.
#[derive(Deserialize)]
#[serde(untagged)]
enum Buffered {
    Reference(Reference),
}

/// A JSON-RPC ID: a string or a number.
fn is_id(raw: &str) -> bool {
    matches!(
        raw.trim_start().as_bytes().first(),
        Some(b'"' | b'-' | b'0'..=b'9')
    )
}

/// The server a request is for, read as agentgateway v1.8.1 does when it
/// sends a request to one server: from a tool or prompt name (`<server>_…`),
/// a resource's URI or a task's ID (`<server>+…`). A request with none goes
/// to every server.
fn target_of(method: &str, params: &Fields) -> Option<String> {
    let (named, server): (String, fn(&str) -> Option<&str>) = match method {
        TOOLS_CALL | "prompts/get" => (text(params, "name")?, tool_server),
        "resources/read"
        | "resources/subscribe"
        | "resources/unsubscribe"
        | "resources/directory/read"
        | "skills/get" => (text(params, "uri")?, resource_server),
        "tasks/get" | "tasks/result" | "tasks/update" | "tasks/cancel" => {
            (text(params, "taskId")?, task_server)
        }
        "completion/complete" => {
            let Buffered::Reference(of) = serde_json::from_str(params.get("ref")?.get()).ok()?;
            match of {
                Reference::Prompt { name, .. } => (name, tool_server),
                Reference::Resource { uri } => (uri, resource_server),
            }
        }
        _ => return None,
    };
    server(&named).filter(|t| !t.is_empty()).map(str::to_owned)
}

fn tool_server(name: &str) -> Option<&str> {
    before(name, '_')
}

fn task_server(id: &str) -> Option<&str> {
    before(id, '+')
}

/// The server a resource's URI names: `skill://<server>/…`,
/// `ui://<server>+…` or `<server>+<uri>`.
fn resource_server(uri: &str) -> Option<&str> {
    if let Some(path) = uri.strip_prefix("skill://") {
        return before(path, '/');
    }
    match uri.split_at_checked("ui://".len()) {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("ui://") => {
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            before(&rest[..end], '+')
        }
        _ => before(uri, '+'),
    }
}

fn before(name: &str, separator: char) -> Option<&str> {
    name.split_once(separator).map(|(before, _)| before)
}

fn text(map: &Fields, key: &str) -> Option<String> {
    serde_json::from_str(map.get(key)?.get()).ok()
}

fn read_call(body: &[u8]) -> Call {
    let Ok(envelope) = serde_json::from_slice::<Envelope>(body) else {
        return Call::default();
    };
    let target = envelope
        .method
        .as_deref()
        .zip(envelope.params.as_ref())
        .and_then(|(method, params)| target_of(method, params));
    let tool = envelope
        .params
        .as_ref()
        .filter(|_| target.is_some() && envelope.method.as_deref() == Some(TOOLS_CALL))
        .and_then(|params| text(params, "name"))
        .and_then(|name| name.split_once('_').map(|(_, tool)| tool.to_owned()));
    Call {
        method: envelope.method,
        id: envelope.id.filter(|id| is_id(id.get())),
        target,
        watched: None,
        tool,
    }
}

#[derive(Serialize)]
struct ToolReply<'a> {
    jsonrpc: &'static str,
    id: &'a RawValue,
    result: ToolResult<'a>,
}

#[derive(Serialize)]
struct ToolResult<'a> {
    content: [TextBlock<'a>; 1],
    #[serde(rename = "isError")]
    is_error: bool,
    #[serde(rename = "resultType", skip_serializing_if = "Option::is_none")]
    result_type: Option<&'static str>,
}

#[derive(Serialize)]
struct TextBlock<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
}

#[derive(Serialize)]
struct ErrorReply<'a> {
    jsonrpc: &'static str,
    id: &'a RawValue,
    error: RpcError<'a>,
}

#[derive(Serialize)]
struct RpcError<'a> {
    code: i32,
    message: &'a str,
}

/// A tool's result that says it failed, which a model reads and can tell the
/// person.
fn tool_error(era: Era, id: &RawValue, text: &str) -> Vec<u8> {
    let reply = ToolReply {
        jsonrpc: "2.0",
        id,
        result: ToolResult {
            content: [TextBlock { kind: "text", text }],
            is_error: true,
            result_type: (era == Era::New).then_some("complete"),
        },
    };
    serde_json::to_vec(&reply).expect("a tool error serializes")
}

fn rpc_error(id: &RawValue, text: &str) -> Vec<u8> {
    let reply = ErrorReply {
        jsonrpc: "2.0",
        id,
        error: RpcError {
            code: INTERNAL_ERROR,
            message: text,
        },
    };
    serde_json::to_vec(&reply).expect("an error serializes")
}

/// The message and, below it, the link for those who can use one.
fn render(message: ToolMessage) -> String {
    match message.connect_url {
        Some(url) => format!("{}\n{url}", message.text),
        None => message.text,
    }
}

/// An SSE event carrying one JSON message.
fn sse_event(json: &[u8]) -> Vec<u8> {
    let mut event = b"event: message\ndata: ".to_vec();
    event.extend_from_slice(json);
    event.extend_from_slice(b"\n\n");
    event
}

/// What to say when a request can't be answered as it was meant to be.
enum Ask<'a> {
    /// A server or the exchange said no.
    Refused {
        status: u16,
        www_authenticate: Option<&'a str>,
    },
    /// A server asked for a URL to be opened.
    UrlElicitation,
    /// A server's answer can't be read.
    Unreadable,
}

impl Ask<'_> {
    /// What to say where no server can be named.
    fn generic(&self) -> &'static str {
        match self {
            Ask::Refused {
                status: 401 | 403, ..
            } => REFUSED,
            Ask::Refused { .. } => FAILED,
            Ask::UrlElicitation => NO_URLS,
            Ask::Unreadable => FAILED,
        }
    }
}

// ---- messages to agentgateway ----------------------------------------------

/// A header set whatever it was before.
fn option(name: &str, value: &str) -> HeaderValueOption {
    HeaderValueOption {
        header: Some(HeaderValue {
            key: name.into(),
            value: String::new(),
            raw_value: value.as_bytes().to_vec(),
        }),
        append_action: 2,
        ..Default::default()
    }
}

fn mutation(set: Vec<(&str, String)>, remove: Vec<&str>) -> Option<CommonResponse> {
    if set.is_empty() && remove.is_empty() {
        return None;
    }
    Some(CommonResponse {
        header_mutation: Some(HeaderMutation {
            set_headers: set.iter().map(|(k, v)| option(k, v)).collect(),
            remove_headers: remove.into_iter().map(str::to_owned).collect(),
        }),
        ..Default::default()
    })
}

fn respond(answer: Answer) -> ProcessingResponse {
    ProcessingResponse {
        response: Some(answer),
        ..Default::default()
    }
}

/// Replaces the response, or ends the stream where the response has begun.
fn immediate_response(
    code: i32,
    content_type: &str,
    body: String,
    details: &'static str,
) -> ProcessingResponse {
    respond(Answer::ImmediateResponse(ImmediateResponse {
        status: Some(HttpStatus { code }),
        headers: Some(HeaderMutation {
            set_headers: vec![HeaderValueOption {
                header: Some(HeaderValue {
                    key: "content-type".into(),
                    value: content_type.into(),
                    raw_value: Vec::new(),
                }),
                ..Default::default()
            }],
            ..Default::default()
        }),
        body,
        grpc_status: None,
        details: details.into(),
    }))
}

fn json_reply(bytes: &[u8]) -> ProcessingResponse {
    let body = String::from_utf8_lossy(bytes).into_owned();
    immediate_response(200, "application/json", body, "upstream_refused")
}

/// For an answer that has no JSON-RPC ID to go to.
fn bad_gateway() -> ProcessingResponse {
    immediate_response(
        502,
        "text/plain",
        "The MCP server could not be used.".into(),
        "upstream_refused",
    )
}

/// The body in place of an error's that isn't passed on, where no request
/// waits for an answer. The status is the server's.
fn not_passed_on() -> Vec<u8> {
    serde_json::json!({
        "error": "not_passed_on",
        "message": "Sekisho didn't pass on what the MCP server said with this status.",
    })
    .to_string()
    .into_bytes()
}

/// For a request the gateway could read another way than the guard. No ID:
/// it may be what is unclear.
fn unclear() -> ProcessingResponse {
    immediate_response(
        400,
        "application/json",
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": {
                "code": INVALID_REQUEST,
                "message": "Sekisho can't read this request for certain, so it didn't pass it on.",
            },
        })
        .to_string(),
        "invalid_request",
    )
}

/// The session ID wasn't started by this person here.
fn not_found() -> ProcessingResponse {
    immediate_response(
        404,
        "application/json",
        serde_json::json!({ "error": "not_found", "reason": "session" }).to_string(),
        "session",
    )
}

// ---- headers ----------------------------------------------------------------

/// Every header called `name`. Ordinary headers arrive as `raw_value` bytes;
/// `value` is accepted too.
fn values(headers: &HttpHeaders, name: &str) -> Vec<String> {
    headers
        .headers
        .iter()
        .flat_map(|map| &map.headers)
        .filter(|h| h.key.eq_ignore_ascii_case(name))
        .map(|h| {
            if h.raw_value.is_empty() {
                h.value.clone()
            } else {
                String::from_utf8_lossy(&h.raw_value).into_owned()
            }
        })
        .collect()
}

/// The one header called `name`: none if there are none or two.
fn single(headers: &HttpHeaders, name: &str) -> Option<String> {
    let mut found = values(headers, name);
    (found.len() == 1).then(|| found.remove(0))
}

// ---- a message for the client ------------------------------------------------

/// Reads a whole answer or an event's data, for `ending` too. Nothing at all
/// is fine.
fn read(text: &str, ending: &mut Ending) -> Read {
    if text.trim().is_empty() {
        return Read::Fine;
    }
    match serde_json::from_str::<Value>(text.trim()) {
        Ok(message) => {
            let asks = asks_for_url(&message);
            ending.heard(&message, asks);
            if asks {
                Read::Asks {
                    notice: is_notice(&message),
                }
            } else {
                Read::Fine
            }
        }
        Err(_) => Read::Unreadable,
    }
}

/// Reads the body of an error status. Unless it is said to be JSON it may be
/// text, which is no message; but what a client could take for JSON is read
/// as JSON, whatever it is said to be.
fn read_error(content_type: &str, body: &[u8], ending: &mut Ending) -> Read {
    if body.trim_ascii().is_empty() {
        return Read::Fine;
    }
    if is_other_text(body) {
        return Read::Unreadable;
    }
    let text = decoded(body);
    let text = trimmed(&text);
    let says_json = content_type.contains("json");
    // A message is an object, alone or in an array.
    let may_be_json = text.starts_with(['{', '[']) && text.contains('{');
    if says_json || may_be_json {
        read(text, ending)
    } else {
        Read::Fine
    }
}

// ---- the record of a tool call -------------------------------------------------

/// Who makes a request to the MCP route, and where it is recorded if it calls
/// a tool.
pub(crate) struct CallLog {
    pub(crate) audit: AuditWriter,
    pub(crate) clock: Clock,
    pub(crate) origin: CallOrigin,
    pub(crate) environment: EnvRef,
    /// The guard's own, which agentgateway passes on (D373).
    pub(crate) request_id: String,
    pub(crate) started: Instant,
}

/// What a tool call is to, as it is recorded.
struct Called {
    /// Nameless where the call names no server of the environment's: the
    /// name is then the client's own words, and so is the tool's.
    entry: Target,
    tool: Option<String>,
    grant_id: Option<Uuid>,
    definition_sha256: Option<[u8; 32]>,
}

/// How a tool call went, as far as the guard has seen.
#[derive(Default)]
struct Ending {
    /// The call's JSON-RPC ID. `None` for one that gets no answer, and for
    /// a request that calls no tool.
    id: Option<Value>,
    /// The first status the client was told.
    client: Option<u16>,
    /// The status that came back for the call.
    answered: Option<u16>,
    /// It is the gateway's own: no server gave one.
    by_gateway: bool,
    /// The call's error came, with or without a code.
    error: bool,
    jsonrpc_code: Option<i64>,
    tool_error: bool,
    /// The call's result or error came, or a refusal by HTTP status.
    complete: bool,
}

impl Ending {
    /// What came back began with `status`. A refusal is whole with its
    /// status: a server's plain 401 has no JSON-RPC body.
    fn answered(&mut self, status: u16) {
        self.answered = Some(status);
        self.complete = status >= 400;
    }

    /// Reads a message of the answer, to see if it is the call's own.
    /// `replaced` is whether Sekisho passes on something else for it, so
    /// that the client never gets the result. An error is one either way.
    fn heard(&mut self, message: &Value, replaced: bool) {
        if let Value::Array(batch) = message {
            for message in batch {
                self.heard(message, replaced);
            }
            return;
        }
        let Some(id) = &self.id else {
            return;
        };
        let to = &message["id"];
        if let Some(error) = message.get("error").filter(|error| !error.is_null()) {
            // One that couldn't say which request it is about is about this
            // one: the stream has no other.
            if self.error || !(to.is_null() || same_id(to, id)) {
                return;
            }
            let code = code_of(&error["code"]);
            if self.is_no_answer(code, error["message"].as_str()) {
                // Of the two statuses this comes with, a server gave the 200.
                if self.answered == Some(500) {
                    self.by_gateway = true;
                    self.complete = false;
                }
                return;
            }
            self.error = true;
            self.jsonrpc_code = code;
            self.complete = true;
        } else if let Some(result) = message.get("result")
            && same_id(to, id)
            && !replaced
        {
            self.tool_error = result["isError"] == Value::Bool(true);
            self.complete = true;
        }
    }

    /// Whether an error is the gateway saying that the server gave no whole
    /// answer. The server may have had the call by then. Where Sekisho knows
    /// that the gateway refused it, the same words mean just that: an older
    /// client is told so of a tool that isn't there. A server that is behind
    /// an agentgateway of its own can answer with these words too, and they
    /// mean the same there.
    fn is_no_answer(&self, code: Option<i64>, message: Option<&str>) -> bool {
        let (Some(status), Some(message)) = (self.answered, message) else {
            return false;
        };
        code == Some(INTERNAL_ERROR.into())
            && match status {
                200..=299 => [STREAM_FAILED, NO_DIRECT_REQUESTS].contains(&message),
                500 => !self.by_gateway && message == SEND_FAILED,
                _ => false,
            }
    }

    /// The outcome and `error.type`. A call without a complete answer is
    /// `unknown` whatever its status says, which is asked first.
    fn outcome(&self) -> (Outcome, Option<String>) {
        if !self.complete {
            return (Outcome::Unknown, None);
        }
        match mcp_outcome(self.answered, self.jsonrpc_code, self.tool_error) {
            // An error without a code: OpenTelemetry's word for the rest.
            (Outcome::Success, _) if self.error => (Outcome::Failure, Some("_OTHER".to_owned())),
            known => known,
        }
    }
}

/// Compared as a client may compare them: 1.0 is the same number as 1.
fn same_id(a: &Value, b: &Value) -> bool {
    a == b || (a.is_number() && b.is_number() && a.as_f64() == b.as_f64())
}

fn code_of(code: &Value) -> Option<i64> {
    // A code written as -32602.0 is that number too.
    code.as_i64()
        .or_else(|| code.as_f64().map(|code| code as i64))
}

// ---- the stream ---------------------------------------------------------------

/// What to do with a response body, set by its headers.
enum Body {
    /// Not looked at.
    Pass,
    /// A JSON answer, or what came with an error status, held until whole.
    Whole { held: Vec<u8>, said: Said },
    /// A stream of events, each looked at as it completes.
    Sse(Events),
}

/// What the headers said of an answer that is held until whole.
enum Said {
    /// It is JSON.
    Json,
    /// An error status, with its content type: the body may be plain text
    /// where that isn't JSON.
    Error(String),
    /// An error status whose body can't be read, whatever is in it.
    UnreadableError,
}

/// What is in a message for the client.
enum Read {
    Fine,
    /// It asks for a URL to be opened.
    Asks {
        /// It is a notice, which no one waits for an answer to.
        notice: bool,
    },
    /// It can't be read, and so can't be passed on.
    Unreadable,
}

/// One request to an MCP route, as the guard follows it.
pub(crate) struct McpStream {
    env: EnvName,
    caller: Caller,
    /// Whether the person's own accounts may be used.
    personal: bool,
    http_method: String,
    era: Era,
    call: Option<Call>,
    /// The servers the environment listed when a request for all of them
    /// began: a GET stream, or a POST that names no one server.
    began_with: Vec<String>,
    body: Body,
    /// The call is to a server Sekisho knows is quarantined, and nothing
    /// says yet whether the gateway answered it.
    asked_quarantined: bool,
    /// Why the caller was refused, for the record of it.
    refused: Option<&'static str>,
    log: CallLog,
    /// What the request calls, if it calls a tool.
    called: Option<Called>,
    ending: Ending,
}

/// Records a tool call when its stream ends, however it ends: whole, cut off,
/// or with the guard's task cancelled.
impl Drop for McpStream {
    fn drop(&mut self) {
        let Some(called) = self.called.take() else {
            return;
        };
        let (outcome, error_type) = self.ending.outcome();
        let CallLog { audit, origin, .. } = &self.log;
        audit.call(ToolCall {
            kind: CallKind::Mcp,
            request_id: Some(self.log.request_id.clone()),
            parent_request_id: None,
            trace_id: origin.trace_id.clone(),
            occurred_at: (self.log.clock)(),
            actor: origin.actor.clone(),
            credential: origin.credential.clone(),
            environment: self.log.environment.clone(),
            entry: called.entry,
            method: TOOLS_CALL.to_owned(),
            tool_name: called.tool,
            client_status: self.ending.client,
            upstream_status: self.ending.answered.filter(|_| !self.ending.by_gateway),
            jsonrpc_code: self.ending.jsonrpc_code,
            tool_error: self.ending.tool_error,
            outcome,
            error_type,
            duration_ms: Some(elapsed_ms(self.log.started)),
            a2a_task_id: None,
            grant_id: called.grant_id,
            definition_sha256: called.definition_sha256,
            tool: origin.tool.clone(),
            user_agent: origin.user_agent.clone(),
        });
    }
}

impl McpStream {
    pub(crate) fn new(env: EnvName, caller: Caller, personal: bool, log: CallLog) -> Self {
        Self {
            env,
            caller,
            personal,
            http_method: "POST".into(),
            era: Era::Old,
            call: None,
            began_with: Vec::new(),
            body: Body::Pass,
            asked_quarantined: false,
            refused: None,
            log,
            called: None,
            ending: Ending::default(),
        }
    }

    /// The client was told `status`, unless it had been told another before.
    pub(crate) fn told(&mut self, status: u16) {
        self.ending.client.get_or_insert(status);
    }

    /// Why the caller was refused, once.
    pub(crate) fn take_refused(&mut self) -> Option<&'static str> {
        self.refused.take()
    }

    /// Why the stream may not go on, if a server it needs is gone: one it
    /// began with, or the one a call is to.
    pub(crate) fn ended(&self, cache: &AuthCache) -> Option<Cut> {
        let call = self.call.as_ref().and_then(|call| call.watched.as_deref());
        let needed = call
            .into_iter()
            .chain(self.began_with.iter().map(String::as_str));
        cache.mcp_gone(&self.env, needed).map(|quarantined| Cut {
            reason: SERVER_REMOVED,
            quarantined,
        })
    }

    pub(crate) async fn handle(
        &mut self,
        guard: &McpGuard,
        cache: &AuthCache,
        message: Message,
    ) -> Step {
        let step = self.answer(guard, cache, message).await;
        for response in step.responses() {
            let told = match &response.response {
                Some(Answer::ImmediateResponse(said)) => said
                    .status
                    .as_ref()
                    .and_then(|status| u16::try_from(status.code).ok()),
                // The status goes on as it came.
                Some(Answer::ResponseHeaders(_)) => self.ending.answered,
                _ => None,
            };
            if let Some(status) = told {
                self.told(status);
            }
        }
        step
    }

    async fn answer(&mut self, guard: &McpGuard, cache: &AuthCache, message: Message) -> Step {
        match message {
            Message::RequestHeaders(headers) => self.request_headers(guard, cache, &headers),
            Message::RequestBody(body) => self.request_body(cache, body),
            Message::ResponseHeaders(headers) => {
                self.response_headers(guard, cache, &headers).await
            }
            Message::ResponseBody(body) => {
                let end = body.end_of_stream;
                match self.response_body(guard, cache, body.body, end).await {
                    Ok(ready) => Step::send(streamed(ready, end)),
                    Err(ended) => ended,
                }
            }
            Message::RequestTrailers(_) => Step::send(respond(Answer::RequestTrailers(
                TrailersResponse::default(),
            ))),
            // A body that trailers follow never said that it ended: what is
            // held of it goes before them.
            Message::ResponseTrailers(_) => {
                match self.response_body(guard, cache, Vec::new(), true).await {
                    Ok(ready) => Step::send(respond(Answer::ResponseTrailers(
                        TrailersResponse::default(),
                    )))
                    .after(ready),
                    Err(ended) => ended,
                }
            }
        }
    }

    fn request_headers(
        &mut self,
        guard: &McpGuard,
        cache: &AuthCache,
        headers: &HttpHeaders,
    ) -> Step {
        self.http_method = single(headers, ":method")
            .unwrap_or_else(|| "POST".into())
            .to_ascii_uppercase();
        self.era = Era::of(single(headers, "mcp-protocol-version").as_deref());
        let mut set = Vec::new();
        let mut remove = Vec::new();
        match values(headers, "mcp-session-id").as_slice() {
            [] => {}
            [bound] => match unbind(&guard.subject_key, &self.env, self.caller.user, bound) {
                Some(id) => set.push(("mcp-session-id", id.to_owned())),
                None => {
                    // The session is someone else's, or no session of ours.
                    self.refused = Some("wrong_person");
                    return Step::last(not_found());
                }
            },
            // Two of them: refuse rather than guess.
            _ => {
                self.refused = Some("invalid_request");
                return Step::last(not_found());
            }
        }
        if self.http_method == "POST" {
            // The body may be changed, which the length would then give away.
            remove.push("content-length");
        }
        if self.http_method == "GET" {
            self.began_with = cache.mcp_listed(&self.env);
        }
        Step::send(respond(Answer::RequestHeaders(HeadersResponse {
            response: mutation(set, remove),
        })))
    }

    /// The body arrives whole (`buffered`), in one message: it says it ends
    /// there unless an HTTP trailer follows.
    fn request_body(&mut self, cache: &AuthCache, body: HttpBody) -> Step {
        let mut mutated = None;
        if self.call.is_none() {
            let Ok(changed) = without_url_mode(&body.body) else {
                self.refused = Some("invalid_request");
                return Step::last(unclear());
            };
            // What the gateway runs is the body as it leaves here.
            let mut call = read_call(changed.as_deref().unwrap_or(&body.body));
            call.watched = call
                .target
                .clone()
                .filter(|t| cache.mcp_server_listed(&self.env, t));
            // A request for no one server goes to all of them, so its answer
            // began with them all. `subscriptions/listen` is one: a
            // 2026-07-28 client's stream for server messages.
            if call.target.is_none() {
                self.began_with = cache.mcp_listed(&self.env);
            }
            // The guard lets it go on; the gateway is what refuses it.
            // `extAuthz` leaves a quarantined server out of `x-sekisho-mcp`,
            // so the target's `condition` removes it even where the gateway's
            // config still has the server (the route's authorization checks
            // it too), and a config with the change has no such target. So the
            // gateway still answers only a request whose `extAuthz` ran before
            // the cache reloaded, here or on a replica that hadn't. Only here
            // is it seen which server the call was for; the answer says
            // whether the gateway refused it or has to be cut.
            self.asked_quarantined = call
                .target
                .as_deref()
                .is_some_and(|t| cache.mcp_quarantined(&self.env, t));
            if call.method.as_deref() == Some(TOOLS_CALL) {
                self.called = Some(self.called(cache, &call));
                self.ending.id = call
                    .id
                    .as_deref()
                    .and_then(|id| serde_json::from_str(id.get()).ok());
            }
            self.call = Some(call);
            mutated = changed.map(|changed| BodyMutation {
                mutation: Some(Mutation::Body(changed)),
            });
        }
        Step::send(respond(Answer::RequestBody(BodyResponse {
            response: mutated.map(|m| CommonResponse {
                body_mutation: Some(m),
                ..Default::default()
            }),
        })))
    }

    /// What a `tools/call` is to, for its record.
    fn called(&self, cache: &AuthCache, call: &Call) -> Called {
        let entry = |id: Option<Uuid>, name: Option<&str>| Target {
            kind: "mcp_server",
            id: id.map(|id| id.to_string()),
            name: name.map(str::to_owned),
        };
        let nameless = Called {
            entry: entry(None, None),
            tool: None,
            grant_id: None,
            definition_sha256: None,
        };
        let (Some(target), Some(tool)) = (&call.target, &call.tool) else {
            return nameless;
        };
        let id = cache.mcp_entry(&self.env, target);
        // Sekisho's own server is in no catalog. A quarantined one is known,
        // though it is not listed.
        if id.is_none() && target != OWN_MCP_SERVER && !cache.mcp_quarantined(&self.env, target) {
            return nameless;
        }
        let (grant_id, definition_sha256) =
            cache.mcp_grant(&self.env, self.caller.user, target, tool);
        Called {
            entry: entry(id, Some(target)),
            tool: Some(tool.clone()),
            grant_id,
            definition_sha256,
        }
    }

    /// Whether the gateway answered a `tools/call` itself, with `status`: its
    /// rules or its config keep the tool from the caller. agentgateway v1.8.1
    /// answers 400, or 500 to an older client, as if there were no such tool.
    /// Where it is the caller's limits or grants that leave the tool out, it
    /// is a refusal (D359), and here is the one place that sees it.
    fn refused_by_gateway(&mut self, cache: &AuthCache, status: u16) {
        let Some(call) = self.call.as_ref().filter(|call| {
            call.method.as_deref() == Some(TOOLS_CALL) && matches!(status, 400 | 500)
        }) else {
            return;
        };
        let (Some(target), Some(tool)) = (&call.target, &call.tool) else {
            self.ending.by_gateway = true;
            return;
        };
        if target == OWN_MCP_SERVER {
            return;
        }
        let key = self.caller.key.as_ref().and_then(|id| cache.key(id));
        let caller = (self.caller.user, self.personal);
        match cache.mcp_tool_reach(key.as_ref(), &self.env, caller, (target, tool)) {
            ToolReach::Reached => {}
            ToolReach::NoServer => self.ending.by_gateway = true,
            ToolReach::NotGranted => {
                self.ending.by_gateway = true;
                self.refused = Some("tool_not_granted");
            }
        }
    }

    /// Whether an error in plain text is the gateway's own, for the record
    /// alone: such an answer isn't read, so its headers have to tell. The
    /// gateway names no charset and its words have a fixed length; and it
    /// gets a token only for a server that people sign in to. A server that
    /// people sign in to is taken for the gateway if its own error has that
    /// status, that length and a bare `text/plain`; any server is if its 404
    /// has.
    fn is_gateways_text(&self, cache: &AuthCache, status: u16, headers: &HttpHeaders) -> bool {
        let says = |words: &str| {
            single(headers, "content-type").as_deref() == Some("text/plain")
                && single(headers, "content-length") == Some(words.len().to_string())
        };
        if status == 404 {
            return says(NO_SESSION);
        }
        let target = self.call.as_ref().and_then(|call| call.target.as_deref());
        target.is_some_and(|target| cache.mcp_signed_in_to(&self.env, target))
            && NO_TOKEN
                .iter()
                .any(|(s, words)| *s == status && says(words))
    }

    async fn response_headers(
        &mut self,
        guard: &McpGuard,
        cache: &AuthCache,
        headers: &HttpHeaders,
    ) -> Step {
        let status: u16 = single(headers, ":status")
            .and_then(|s| s.parse().ok())
            .unwrap_or(200);
        self.ending.answered(status);
        let said_type = content_type(headers);
        let content_type = said_type.as_deref().unwrap_or_default();
        // A 2xx means the gateway passed the call on: its config still had the
        // server. Sekisho knows better, so the answer is cut, unless the
        // quarantine was lifted meanwhile.
        // agentgateway v1.8.1 refuses one for a server it has removed with 400
        // (no such target, to a 2026-07-28 client), 500 (the same, to an older
        // client) or 404 (`session not found`: an older client's session from
        // before the quarantine, while the config still has the server or when
        // the gateway has to restore the session).
        if std::mem::take(&mut self.asked_quarantined) {
            let passed_on = (200..300).contains(&status);
            let listed_again = self.call.as_mut().filter(|call| {
                passed_on
                    && call
                        .target
                        .as_deref()
                        .is_some_and(|t| cache.mcp_server_listed(&self.env, t))
            });
            match listed_again {
                // Watched from here, like any call that was let through.
                Some(call) => call.watched.clone_from(&call.target),
                None => {
                    self.refused = Some(QUARANTINED);
                    if passed_on {
                        return Step::last(immediate(403, "forbidden", SERVER_REMOVED));
                    }
                    self.ending.by_gateway = true;
                }
            }
        }
        // agentgateway forwards a server's redirect, and a client that
        // follows one leaves the gateway with what it sent.
        if is_redirect(headers) {
            tracing::warn!(env = %self.env, status, "ended an MCP server's redirect");
            return Step::last(bad_gateway());
        }
        let refused = matches!(status, 401 | 403);
        // agentgateway's own failure to get a token for the server, as far as
        // the client is concerned.
        let failed = matches!(status, 400 | 500 | 502) && content_type.starts_with("text/plain");
        if self.is_gateways_text(cache, status, headers) {
            self.ending.by_gateway = true;
        }
        if !refused && !failed && !self.ending.by_gateway {
            self.refused_by_gateway(cache, status);
        }
        if refused || failed {
            let www = if refused {
                single(headers, "www-authenticate")
            } else {
                None
            };
            let ask = Ask::Refused {
                status,
                www_authenticate: www.as_deref(),
            };
            return Step::last(match self.answer_for(guard, cache, ask).await {
                Some(json) => json_reply(&json),
                None => bad_gateway(),
            });
        }
        let mut set = Vec::new();
        let mut remove = Vec::new();
        let ids = values(headers, "mcp-session-id");
        if let [id] = ids.as_slice() {
            let bound = bind(&guard.subject_key, &self.env, self.caller.user, id);
            set.push(("mcp-session-id", bound));
        }
        let events = content_type.starts_with("text/event-stream");
        let encoded = is_encoded(headers);
        self.body = if !(200..300).contains(&status) {
            // An error's body is forwarded as the server sent it, whatever it
            // calls itself, and a client reads it. Its status and the other
            // headers go on, since they tell the client what to do next.
            // The body may be replaced, which the length would give away.
            remove.push("content-length");
            // No error is a stream of events.
            let unreadable = encoded || events || says_other_charset(content_type);
            let said = if let Some(said) = said_type.clone().filter(|_| !unreadable) {
                Said::Error(said)
            } else {
                remove.push("content-encoding");
                set.push(("content-type", "application/json".to_owned()));
                Said::UnreadableError
            };
            Body::Whole {
                held: Vec::new(),
                said,
            }
        } else if encoded || said_type.is_none() {
            // agentgateway reads a 2xx answer, decompresses it and writes its
            // own, so none is like this.
            tracing::warn!(
                env = %self.env, status,
                "ended an MCP server's answer whose headers say it can't be read"
            );
            return Step::last(bad_gateway());
        } else if events {
            Body::Sse(Events::default())
        } else if content_type.starts_with("application/json") {
            remove.push("content-length");
            Body::Whole {
                held: Vec::new(),
                said: Said::Json,
            }
        } else {
            Body::Pass
        };
        Step::send(respond(Answer::ResponseHeaders(HeadersResponse {
            response: mutation(set, remove),
        })))
    }

    /// What of the answer may go on now that `chunk` has arrived, or how the
    /// answer ends here.
    async fn response_body(
        &mut self,
        guard: &McpGuard,
        cache: &AuthCache,
        chunk: Vec<u8>,
        end: bool,
    ) -> Result<Vec<u8>, Step> {
        match std::mem::replace(&mut self.body, Body::Pass) {
            Body::Pass => Ok(chunk),
            Body::Whole { mut held, said } => {
                held.extend_from_slice(&chunk);
                // Too much to look at, so nothing of it goes on: a request for
                // a URL could be hidden behind the padding.
                let unreadable = matches!(said, Said::UnreadableError) && !held.is_empty();
                let read = if unreadable || held.len() > MOST_READ {
                    Read::Unreadable
                } else if !end {
                    self.body = Body::Whole { held, said };
                    return Ok(Vec::new());
                } else {
                    match &said {
                        Said::Json => read(&decoded(&held), &mut self.ending),
                        Said::Error(content_type) => {
                            read_error(content_type, &held, &mut self.ending)
                        }
                        Said::UnreadableError => Read::Fine,
                    }
                };
                let ask = match read {
                    Read::Fine => return Ok(held),
                    Read::Asks { .. } => Ask::UrlElicitation,
                    Read::Unreadable => self.unreadable(),
                };
                Err(match self.answer_for(guard, cache, ask).await {
                    Some(json) => Step::last(streamed(json, true)),
                    None if matches!(said, Said::Json) => Step::last(bad_gateway()),
                    None => Step::last(streamed(not_passed_on(), true)),
                })
            }
            Body::Sse(mut events) => {
                let mut ready = Vec::new();
                let mut cut = events.push(&chunk);
                let too_large = events.too_large();
                if end {
                    cut.extend(events.finish());
                }
                for event in cut {
                    let data = event.data.as_deref().unwrap_or_default();
                    let ask = match read(data, &mut self.ending) {
                        Read::Fine => {
                            ready.extend_from_slice(&event.raw);
                            continue;
                        }
                        // What the client asks for next tells it why.
                        Read::Asks { notice: true } => None,
                        Read::Asks { notice: false } => {
                            self.answer_for(guard, cache, Ask::UrlElicitation).await
                        }
                        Read::Unreadable => return Err(self.cut(guard, cache, ready).await),
                    };
                    match ask {
                        // The call is answered: nothing more of the stream.
                        Some(json) => {
                            ready.extend_from_slice(&sse_event(&json));
                            return Err(Step::last(streamed(ready, true)));
                        }
                        // Nothing is waiting for an answer: the event is lost.
                        None => tracing::warn!(
                            env = %self.env,
                            "dropped an MCP server's request to open a URL"
                        ),
                    }
                }
                if too_large {
                    return Err(self.cut(guard, cache, ready).await);
                }
                if !end {
                    self.body = Body::Sse(events);
                }
                Ok(ready)
            }
        }
    }

    fn unreadable(&self) -> Ask<'static> {
        tracing::warn!(env = %self.env, "ended an MCP server's answer that can't be read");
        Ask::Unreadable
    }

    /// Ends a stream at an event that can't be read, after the `ready` ones:
    /// with an answer to the call, if there is one to answer.
    async fn cut(&self, guard: &McpGuard, cache: &AuthCache, mut ready: Vec<u8>) -> Step {
        match self.answer_for(guard, cache, self.unreadable()).await {
            Some(json) => {
                ready.extend_from_slice(&sse_event(&json));
                Step::last(streamed(ready, true))
            }
            None => Step::last(bad_gateway()).after(ready),
        }
    }

    /// The JSON answer to the request, if it has an ID to be answered at:
    /// a tool error for a call to a listed server, an error for the rest.
    async fn answer_for(
        &self,
        guard: &McpGuard,
        cache: &AuthCache,
        ask: Ask<'_>,
    ) -> Option<Vec<u8>> {
        let call = self.call.as_ref()?;
        let id = call.id.as_deref()?;
        let usable = call.target.as_deref().filter(|target| {
            cache
                .mcp_targets(&self.env, self.caller.user, self.personal)
                .iter()
                .any(|t| t == target)
        });
        let Some(target) = usable else {
            return Some(rpc_error(id, ask.generic()));
        };
        let message = match ask {
            Ask::Refused {
                status,
                www_authenticate,
            } => {
                guard
                    .refusals
                    .refused(&self.caller, &self.env, target, status, www_authenticate)
                    .await
            }
            Ask::UrlElicitation => {
                guard
                    .refusals
                    .url_elicitation(&self.caller, &self.env, target)
                    .await
            }
            // Not a matter of the person's connection.
            Ask::Unreadable => ToolMessage {
                text: ask.generic().to_owned(),
                connect_url: None,
            },
        };
        let text = render(message);
        Some(if call.method.as_deref() == Some(TOOLS_CALL) {
            tool_error(self.era, id, &text)
        } else {
            rpc_error(id, &text)
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(body: &Value) -> Call {
        read_call(body.to_string().as_bytes())
    }

    fn id_of(call: &Call) -> Option<&str> {
        call.id.as_deref().map(RawValue::get)
    }

    #[test]
    fn a_calls_server_is_the_start_of_its_name() {
        let c = call(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                              "params": { "name": "github_create_issue" } }));
        assert_eq!(c.target.as_deref(), Some("github"));
        let c = call(&json!({ "jsonrpc": "2.0", "id": 1, "method": "prompts/get",
                              "params": { "name": "wiki_summary" } }));
        assert_eq!(c.target.as_deref(), Some("wiki"));
        let c = call(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read",
                              "params": { "uri": "wiki+file:///a_b" } }),
        );
        assert_eq!(c.target.as_deref(), Some("wiki"));
        let c = call(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tasks/get",
                              "params": { "taskId": "wiki+123" } }));
        assert_eq!(c.target.as_deref(), Some("wiki"));
    }

    /// Each form agentgateway sends to one server (v1.8.1).
    #[test]
    fn every_request_for_one_server_names_it() {
        for (method, params) in [
            ("resources/subscribe", json!({ "uri": "wiki+file:///a" })),
            ("resources/unsubscribe", json!({ "uri": "wiki+file:///a" })),
            ("resources/read", json!({ "uri": "ui://wiki+app/a+b.html" })),
            ("resources/read", json!({ "uri": "UI://wiki+app" })),
            (
                "resources/read",
                json!({ "uri": "skill://wiki/notes/a+b.md" }),
            ),
            (
                "resources/directory/read",
                json!({ "uri": "skill://wiki/notes" }),
            ),
            (
                "skills/get",
                json!({ "uri": "skill://wiki/notes/SKILL.md" }),
            ),
            ("tasks/update", json!({ "taskId": "wiki+1" })),
            ("tasks/cancel", json!({ "taskId": "wiki+1" })),
            (
                "completion/complete",
                json!({ "ref": { "type": "ref/prompt", "name": "wiki_greet" } }),
            ),
            (
                "completion/complete",
                json!({ "ref": { "type": "ref/resource", "uri": "wiki+file:///{p}" } }),
            ),
        ] {
            let c = call(&json!({ "id": 1, "method": method, "params": params }));
            assert_eq!(c.target.as_deref(), Some("wiki"), "{method} {params}");
        }
    }

    /// The gateway ignores a field a method doesn't take, whatever it holds,
    /// so one can't hide which server a call is for.
    #[test]
    fn a_field_the_method_doesnt_take_hides_nothing() {
        for params in [
            json!({ "name": "wiki_do", "uri": 1 }),
            json!({ "name": "wiki_do", "taskId": {} }),
            json!({ "name": "wiki_do", "ref": "x" }),
        ] {
            let c = call(&json!({ "id": 1, "method": "tools/call", "params": params }));
            assert_eq!(c.target.as_deref(), Some("wiki"), "{params}");
        }
    }

    #[test]
    fn what_names_no_server_has_none() {
        for body in [
            json!({ "id": 1, "method": "tools/list" }),
            json!({ "id": 1, "method": "tools/call", "params": { "name": "nosep" } }),
            json!({ "id": 1, "method": "tools/call", "params": { "name": "_x" } }),
            json!({ "id": 1, "method": "tools/call", "params": {} }),
            json!({ "id": 1, "method": "ping", "params": { "name": "a_b" } }),
        ] {
            assert_eq!(call(&body).target, None, "{body}");
        }
    }

    /// A key like the one a request is refused for (`Unclear`), which the
    /// gateway takes as any other: it can't make a request unreadable.
    #[test]
    fn a_key_serde_json_keeps_for_numbers_hides_nothing() {
        for params in [
            r#"{"name":"wiki_do","arguments":{"$serde_json::private::Number":true}}"#,
            r#"{"name":"wiki_do","_meta":{"a":{"$serde_json::private::Number":"1"}}}"#,
            r#"{"$serde_json::private::Number":1,"name":"wiki_do"}"#,
        ] {
            let body = format!(r#"{{"id":4,"method":"tools/call","params":{params}}}"#);
            let c = read_call(body.as_bytes());
            assert_eq!(
                (c.target.as_deref(), id_of(&c)),
                (Some("wiki"), Some("4")),
                "{params}"
            );
        }
    }

    /// Every form of a completion's `ref` the gateway takes.
    #[test]
    fn a_completions_reference_is_read_as_the_gateway_reads_it() {
        for of in [
            json!(["ref/prompt", "wiki_greet", null]),
            json!({ "type": 1, "name": "wiki_greet" }),
            json!(["ref/resource", "wiki+file:///a"]),
            json!({ "type": 0, "uri": "wiki+file:///a" }),
        ] {
            let c = call(&json!({ "id": 1, "method": "completion/complete",
                                  "params": { "ref": of } }));
            assert_eq!(c.target.as_deref(), Some("wiki"), "{of}");
        }
    }

    #[test]
    fn only_a_string_or_a_number_can_be_answered() {
        for (body, id) in [
            (r#"{"id":"a","method":"x"}"#, Some(r#""a""#)),
            (r#"{"id":-7,"method":"x"}"#, Some("-7")),
            (r#"{"id": 1.50 ,"method":"x"}"#, Some("1.50")),
            (r#"{"id":null,"method":"x"}"#, None),
            (r#"{"id":{},"method":"x"}"#, None),
            (r#"{"id":[1],"method":"x"}"#, None),
            (r#"{"id":true,"method":"x"}"#, None),
            (r#"{"method":"notifications/initialized"}"#, None),
            (r#"[{"id":1,"method":"x"}]"#, None),
            (r#"not json"#, None),
            (r#"{"id":1,"method":"x","params":[1]}"#, None),
        ] {
            let c = read_call(body.as_bytes());
            assert_eq!(id_of(&c), id, "{body}");
        }
    }

    #[test]
    fn a_tool_error_is_a_result_that_says_it_failed() {
        let id = RawValue::from_string("\"a\"".into()).unwrap();
        let old: Value = serde_json::from_slice(&tool_error(Era::Old, &id, "no")).unwrap();
        assert_eq!(
            old,
            json!({ "jsonrpc": "2.0", "id": "a", "result": {
                "content": [{ "type": "text", "text": "no" }], "isError": true } })
        );
        let new: Value = serde_json::from_slice(&tool_error(Era::New, &id, "no")).unwrap();
        assert_eq!(new["result"]["resultType"], "complete");
    }

    #[test]
    fn an_error_is_an_internal_error() {
        let id = RawValue::from_string("5".into()).unwrap();
        let sent: Value = serde_json::from_slice(&rpc_error(&id, "no")).unwrap();
        assert_eq!(
            sent,
            json!({ "jsonrpc": "2.0", "id": 5, "error": { "code": -32603, "message": "no" } })
        );
    }

    #[test]
    fn only_the_newest_protocol_is_new() {
        assert_eq!(Era::of(Some("2026-07-28")), Era::New);
        for old in [None, Some("2025-11-25"), Some("2025-03-26"), Some("")] {
            assert_eq!(Era::of(old), Era::Old, "{old:?}");
        }
    }

    #[test]
    fn a_link_goes_under_the_words() {
        let message = ToolMessage {
            text: "Sign in again.".into(),
            connect_url: Some(Url::parse("https://sekisho.test/connect/x").unwrap()),
        };
        assert_eq!(
            render(message),
            "Sign in again.\nhttps://sekisho.test/connect/x"
        );
        let message = ToolMessage {
            text: "Sign in again.".into(),
            connect_url: None,
        };
        assert_eq!(render(message), "Sign in again.");
    }
}
