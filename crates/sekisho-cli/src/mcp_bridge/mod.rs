//! `sekisho mcp <env>` (D280): a local MCP server on stdin and stdout that
//! forwards every message to the environment's MCP endpoint, for coding
//! tools over SSH and in CI, where their own sign-in can't come back.
//!
//! It is a stdio server of MCP 2025-11-25 and earlier. Each line is one
//! JSON-RPC object, sent unchanged as one POST; every answer is written as
//! one line, its JSON unchanged but for line breaks between tokens. Nothing
//! goes to stdout but MCP messages; logs go to stderr and never hold a token
//! or a message's contents.
//!
//! - Nothing is sent until `initialize` is answered; then requests run at
//!   once, each on its own stream. After `notifications/initialized` a GET
//!   stream carries what the server sends unasked.
//! - A session the server forgot (404) is started again once, with the
//!   saved `initialize`, however many requests found it gone; each is sent
//!   once more, and the tool is told its lists changed.
//! - A request is never sent twice if the server may have run it.
//! - Tokens are kept in memory and renewed 2 minutes before they expire; a
//!   401 renews it and tries once more. When renewing fails, each request
//!   says to sign in, and the next one tries again: no restart needed.

mod http;
pub mod sse;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ::http::StatusCode;
use hyper::body::Bytes;
use serde::Deserialize;
use serde_json::value::RawValue;
use time::OffsetDateTime;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{OnceCell, mpsc, watch};
use tokio::task::JoinSet;

use self::http::{Answer, Ended, Failed, Http, Sent};
use crate::adapters::Tool;
use crate::config::ServerUrl;
use crate::endpoint_token::EndpointToken;
use crate::output::{CliError, Exit};

/// The longest line read from stdin: what the gateway takes in one request.
pub const LINE_LIMIT: usize = 2 << 20;
/// A token with less than this left is renewed before it is sent.
pub const RENEW_BEFORE: time::Duration = time::Duration::minutes(2);
/// How long the DELETE that ends the session may take when stopping, so the
/// whole stop takes under 2 seconds.
const DELETE_WITHIN: Duration = Duration::from_millis(1_500);
/// The first and the longest wait before a GET stream is opened again.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// JSON-RPC error codes the bridge answers with itself. Its own are in the
/// implementation range away from those MCP (-32002, -32042), its SDKs
/// (-32000, -32001) and agentgateway (-32001 to -32003) use, since servers'
/// errors pass through unchanged.
pub mod codes {
    pub const PARSE: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// Sekisho needs the person to sign in again.
    pub const SIGN_IN: i64 = -32060;
    /// The connection dropped after the request was sent.
    pub const MAY_HAVE_RUN: i64 = -32061;
    /// Sekisho couldn't be reached, or answered in a way the bridge can't
    /// pass on.
    pub const UNAVAILABLE: i64 = -32062;
}

type Boxed<T> = Pin<Box<dyn Future<Output = Result<T, CliError>> + Send>>;
/// Finds the endpoint: from the server's delivery document, never from
/// the arguments, the folder or the lock.
pub type FindEndpoint = Arc<dyn Fn() -> Boxed<ServerUrl> + Send + Sync>;
/// Gets a token for the endpoint.
pub type FetchToken = Arc<dyn Fn(ServerUrl) -> Boxed<EndpointToken> + Send + Sync>;

/// How much the bridge says on stderr: `SEKISHO_MCP_LOG`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Off,
    Error,
    Info,
    Debug,
}

impl Level {
    /// `off`, `error` (the default), `info` or `debug`.
    pub fn parse(text: Option<&str>) -> Self {
        match text.map(str::trim) {
            Some("off") => Level::Off,
            Some("info") => Level::Info,
            Some("debug") => Level::Debug,
            _ => Level::Error,
        }
    }
}

/// What the bridge runs with.
pub struct Bridge {
    pub endpoint: FindEndpoint,
    pub tokens: FetchToken,
    /// Named in `x-sekisho-tool` (D273).
    pub tool: Option<Tool>,
    pub log: Level,
}

/// The session as the bridge knows it.
#[derive(Default)]
struct Session {
    id: Option<String>,
    version: Option<String>,
    /// Counts the sessions: a new one after each start again.
    generation: u64,
    /// The tool's `initialize` and `notifications/initialized`, sent again
    /// to start a session the server forgot.
    initialize: Option<Bytes>,
    initialized: Option<Bytes>,
    /// The list-changed notifications the first answer offers.
    offered: Vec<&'static str>,
}

struct Inner {
    find: FindEndpoint,
    fetch: FetchToken,
    tool: Option<Tool>,
    log: Level,
    http: OnceCell<Arc<Http>>,
    /// Held while a token is fetched, so one fetch serves everyone.
    token: tokio::sync::Mutex<Option<EndpointToken>>,
    session: Mutex<Session>,
    /// Held while a forgotten session is started again.
    restart: tokio::sync::Mutex<()>,
    /// Requests the server sent, by ID, and the session they came in.
    server_requests: Mutex<HashMap<String, u64>>,
    /// The session's generation, for the GET stream to follow.
    generation: watch::Sender<u64>,
    out: mpsc::Sender<String>,
}

/// What a line from the tool is.
#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow, default)]
    id: Option<&'a RawValue>,
    #[serde(default)]
    method: Option<String>,
}

/// The JSON text of a message on one line: line breaks only ever sit
/// between JSON tokens (a string can't hold one unescaped), so each becomes
/// a space and nothing else changes.
fn one_line(json: &str) -> String {
    json.replace(['\r', '\n'], " ")
}

fn error_line(id: Option<&str>, code: i64, message: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{}}}",
        id.unwrap_or("null"),
        serde_json::json!({ "code": code, "message": message })
    )
}

/// Whether two JSON-RPC IDs are the same: as written, or as JSON values.
fn same_id(a: &str, b: &str) -> bool {
    a.trim() == b.trim()
        || matches!(
            (
                serde_json::from_str::<serde_json::Value>(a),
                serde_json::from_str::<serde_json::Value>(b),
            ),
            (Ok(x), Ok(y)) if x == y
        )
}

/// Why a request got no answer from the server.
enum Refused {
    SignIn(String),
    /// Sent, but the connection dropped before the answer: it isn't sent
    /// again.
    MayHaveRun(String),
    Other(String),
}

impl Refused {
    fn line(&self, id: &str) -> String {
        match self {
            Refused::SignIn(why) => error_line(Some(id), codes::SIGN_IN, why),
            Refused::MayHaveRun(why) => error_line(Some(id), codes::MAY_HAVE_RUN, why),
            Refused::Other(why) => error_line(Some(id), codes::UNAVAILABLE, why),
        }
    }
}

const SIGN_IN: &str = "Sekisho needs you to sign in again: run `sekisho login` \
     (with `--device` over SSH), then try again; the tool needn't restart";

fn refused_by(e: CliError) -> Refused {
    if e.exit == Exit::NotSignedIn {
        Refused::SignIn(SIGN_IN.to_owned())
    } else {
        Refused::Other(e.message)
    }
}

impl Inner {
    fn log(&self, level: Level, text: &str) {
        if level <= self.log && level != Level::Off {
            eprintln!("sekisho mcp: {text}");
        }
    }

    async fn write(&self, line: String) {
        let _ = self.out.send(line).await;
    }

    async fn http(&self) -> Result<Arc<Http>, Refused> {
        self.http
            .get_or_try_init(|| async {
                let endpoint = (self.find)().await?;
                Http::new(endpoint, self.tool).map(Arc::new)
            })
            .await
            .cloned()
            .map_err(refused_by)
    }

    /// The token to send, renewed when under [`RENEW_BEFORE`] is left.
    async fn token(&self, http: &Http) -> Result<String, Refused> {
        let mut held = self.token.lock().await;
        let now = OffsetDateTime::now_utc();
        if let Some(token) = held.as_ref()
            && token.expires_at.is_none_or(|at| at - RENEW_BEFORE > now)
        {
            return Ok(token.secret().to_owned());
        }
        *held = None;
        let token = (self.fetch)(http.endpoint().clone()).await.map_err(|e| {
            self.log(Level::Info, "couldn't get a token for the endpoint");
            refused_by(e)
        })?;
        self.log(Level::Debug, "got a token for the endpoint");
        let secret = token.secret().to_owned();
        *held = Some(token);
        Ok(secret)
    }

    /// Forgets `used`, which the endpoint refused, unless it was replaced.
    async fn forget(&self, used: &str) {
        let mut held = self.token.lock().await;
        if held.as_ref().is_some_and(|t| t.secret() == used) {
            *held = None;
        }
    }

    /// Whether the held token is an environment key, which can't be renewed.
    async fn is_key(&self) -> bool {
        self.token
            .lock()
            .await
            .as_ref()
            .is_some_and(|t| t.expires_at.is_none())
    }

    fn snapshot(&self) -> (Option<String>, Option<String>, u64) {
        let s = self.session.lock().unwrap();
        (s.id.clone(), s.version.clone(), s.generation)
    }

    /// Passes one message from the server on, keeping its requests' IDs.
    /// Gives its ID when it is an answer.
    async fn pass_on(&self, json: &str, generation: u64) -> Option<String> {
        if json.trim().is_empty() {
            // A stream's priming event.
            return None;
        }
        let Ok(envelope) = serde_json::from_str::<Envelope>(json) else {
            self.log(
                Level::Error,
                "dropped a message from the server that isn't a JSON-RPC object",
            );
            return None;
        };
        let id = envelope.id.map(|id| id.get().to_owned());
        if envelope.method.is_some() {
            if let Some(id) = &id {
                self.server_requests
                    .lock()
                    .unwrap()
                    .insert(id.clone(), generation);
            }
            self.write(one_line(json)).await;
            return None;
        }
        self.write(one_line(json)).await;
        id
    }

    /// Passes one message on; whether it answers `wanted`. The answer to
    /// `initialize` also sets the session's version and what it offers.
    async fn answered(
        &self,
        json: &str,
        generation: u64,
        wanted: Option<&str>,
        initialize: bool,
    ) -> bool {
        let id = self.pass_on(json, generation).await;
        let answers = matches!((id, wanted), (Some(id), Some(w)) if same_id(&id, w));
        if answers && initialize {
            self.keep(json);
        }
        answers
    }

    /// Keeps what an `initialize` answer says.
    fn keep(&self, json: &str) {
        let Ok(answer) = serde_json::from_str::<serde_json::Value>(json) else {
            return;
        };
        let mut s = self.session.lock().unwrap();
        s.version = answer["result"]["protocolVersion"]
            .as_str()
            .map(str::to_owned);
        s.offered = offered(&answer);
        // Wakes the GET stream, which may be waiting for a session.
        let _ = self.generation.send(s.generation);
    }

    /// Passes on a JSON answer: an object, or an old server's array.
    async fn pass_on_json(
        &self,
        bytes: &[u8],
        generation: u64,
        wanted: Option<&str>,
        initialize: bool,
    ) -> bool {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return false;
        };
        let mut answered = false;
        if text.trim_start().starts_with('[') {
            let Ok(all) = serde_json::from_str::<Vec<&RawValue>>(text) else {
                return false;
            };
            for one in all {
                answered |= self
                    .answered(one.get(), generation, wanted, initialize)
                    .await;
            }
        } else if serde_json::from_str::<&RawValue>(text).is_ok() {
            answered = self.answered(text, generation, wanted, initialize).await;
        }
        answered
    }
}

/// What became of one POST.
enum Posted {
    /// The answer to the request was passed on, or a notification taken.
    Done,
    /// The server forgot the session (404): nothing was processed.
    Forgotten,
    /// The token was refused: nothing was processed.
    Unauthorized,
    Refused(Refused),
    /// The request may have run, but no answer came.
    Lost,
}

impl Inner {
    /// POSTs `message` once and passes on what comes back. `id` is the
    /// request's, if it is one.
    async fn post_once(
        &self,
        http: &Http,
        token: &str,
        message: &Bytes,
        id: Option<&str>,
        initialize: bool,
    ) -> Posted {
        let (session, version, generation) = if initialize {
            (None, None, self.snapshot().2)
        } else {
            self.snapshot()
        };
        let sent = Sent {
            token,
            session: session.as_deref(),
            version: version.as_deref(),
        };
        let (answer, new_session) = match http.post(&sent, message.clone()).await {
            Ok(answered) => answered,
            Err(Failed::NotSent(why)) => {
                self.log(Level::Info, "couldn't reach the endpoint");
                return Posted::Refused(Refused::Other(format!(
                    "can't reach Sekisho's MCP endpoint: {why}"
                )));
            }
            Err(Failed::Lost(why)) => {
                self.log(Level::Debug, &format!("a POST's connection dropped: {why}"));
                return Posted::Lost;
            }
        };
        if initialize {
            let mut s = self.session.lock().unwrap();
            s.id = new_session;
        }
        match answer {
            Answer::Accepted => {
                if id.is_some() {
                    Posted::Refused(Refused::Other(
                        "Sekisho took the request but sent no answer".to_owned(),
                    ))
                } else {
                    Posted::Done
                }
            }
            Answer::Json(bytes) => {
                if self.pass_on_json(&bytes, generation, id, initialize).await || id.is_none() {
                    Posted::Done
                } else {
                    Posted::Refused(Refused::Other(
                        "Sekisho's answer isn't an answer to the request".to_owned(),
                    ))
                }
            }
            Answer::Stream(mut stream) => loop {
                match stream.next().await {
                    Ok(event) => {
                        if self.answered(&event.data, generation, id, initialize).await {
                            return Posted::Done;
                        }
                    }
                    Err(Ended::Closed) if id.is_none() => return Posted::Done,
                    Err(Ended::Closed) => return Posted::Lost,
                    Err(Ended::Broken(why)) => {
                        self.log(Level::Debug, &format!("a POST's stream broke: {why}"));
                        return Posted::Lost;
                    }
                }
            },
            Answer::Other(StatusCode::UNAUTHORIZED, _) => Posted::Unauthorized,
            Answer::Other(StatusCode::NOT_FOUND, _) if session.is_some() => Posted::Forgotten,
            Answer::Other(status, _) if status.is_redirection() => {
                Posted::Refused(Refused::Other(format!(
                    "Sekisho's MCP endpoint answered with a redirect ({}), which the bridge never follows",
                    status.as_u16()
                )))
            }
            Answer::Other(status, body) => {
                // An error the server wrote as an answer to the request.
                if id.is_some() && self.pass_on_json(&body, generation, id, initialize).await {
                    return Posted::Done;
                }
                Posted::Refused(Refused::Other(format!(
                    "Sekisho's MCP endpoint answered {}",
                    status.as_u16()
                )))
            }
        }
    }

    /// Sends one message, renewing a refused token once and starting a
    /// forgotten session again once. Gives why it failed.
    async fn send(
        &self,
        message: &Bytes,
        id: Option<&str>,
        initialize: bool,
    ) -> Result<(), Refused> {
        let http = self.http().await?;
        let mut renewed = false;
        let mut restarted = false;
        loop {
            let token = self.token(&http).await?;
            let generation = self.snapshot().2;
            match self.post_once(&http, &token, message, id, initialize).await {
                Posted::Done => return Ok(()),
                Posted::Refused(why) => return Err(why),
                Posted::Lost => {
                    return Err(Refused::MayHaveRun(
                        "the connection to Sekisho dropped before the answer came: \
                         the request may have run"
                            .to_owned(),
                    ));
                }
                Posted::Unauthorized if !renewed => {
                    renewed = true;
                    self.forget(&token).await;
                }
                Posted::Unauthorized => {
                    self.forget(&token).await;
                    return Err(if self.is_key().await {
                        Refused::Other(
                            "Sekisho refused SEKISHO_KEY: it may be revoked, suspended or expired"
                                .to_owned(),
                        )
                    } else {
                        Refused::SignIn(SIGN_IN.to_owned())
                    });
                }
                Posted::Forgotten if !restarted => {
                    restarted = true;
                    self.start_again(&http, generation).await?;
                    // Starting again sent `notifications/initialized`.
                    let initialized = self.session.lock().unwrap().initialized.clone();
                    if initialized.as_ref() == Some(message) {
                        return Ok(());
                    }
                }
                Posted::Forgotten => {
                    return Err(Refused::Other(
                        "Sekisho forgot the MCP session again just after it was started again"
                            .to_owned(),
                    ));
                }
            }
        }
    }

    /// Starts the session again after the server forgot session
    /// `generation`, unless that has been done already.
    async fn start_again(&self, http: &Http, generation: u64) -> Result<(), Refused> {
        let _held = self.restart.lock().await;
        let (initialize, initialized, version, offered) = {
            let s = self.session.lock().unwrap();
            if s.generation != generation {
                return Ok(());
            }
            (
                s.initialize.clone(),
                s.initialized.clone(),
                s.version.clone(),
                s.offered.clone(),
            )
        };
        let Some(initialize) = initialize else {
            return Err(Refused::Other("Sekisho forgot the MCP session".to_owned()));
        };
        self.log(
            Level::Info,
            "the server forgot the session: starting it again",
        );
        let answer = self.post_quietly(http, &initialize, None, None).await?;
        let (session, answered) = answer;
        let answered_version = answered
            .as_ref()
            .and_then(|a| a.get("result"))
            .and_then(|r| r.get("protocolVersion"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        if session.is_none() || answered_version != version {
            return Err(Refused::Other(
                "Sekisho couldn't start the MCP session again".to_owned(),
            ));
        }
        if let Some(initialized) = initialized {
            self.post_quietly(http, &initialized, session.as_deref(), version.as_deref())
                .await?;
        }
        {
            let mut s = self.session.lock().unwrap();
            s.id = session;
            s.generation += 1;
            let _ = self.generation.send(s.generation);
        }
        self.server_requests
            .lock()
            .unwrap()
            .retain(|_, g| *g != generation);
        for method in offered {
            self.write(format!("{{\"jsonrpc\":\"2.0\",\"method\":\"{method}\"}}"))
                .await;
        }
        Ok(())
    }

    /// POSTs a message whose answer is the bridge's alone (starting a
    /// session again): gives the session ID and the answer, if one came.
    async fn post_quietly(
        &self,
        http: &Http,
        message: &Bytes,
        session: Option<&str>,
        version: Option<&str>,
    ) -> Result<(Option<String>, Option<serde_json::Value>), Refused> {
        let mut renewed = false;
        loop {
            let token = self.token(http).await?;
            let sent = Sent {
                token: &token,
                session,
                version,
            };
            let failed =
                || Refused::Other("Sekisho couldn't start the MCP session again".to_owned());
            let (answer, new_session) = http
                .post(&sent, message.clone())
                .await
                .map_err(|_| failed())?;
            let first = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).ok();
            return match answer {
                Answer::Accepted => Ok((new_session, None)),
                Answer::Json(bytes) => Ok((new_session, first(&bytes))),
                Answer::Stream(mut stream) => loop {
                    match stream.next().await {
                        Ok(event) => {
                            let value = first(event.data.as_bytes());
                            if value.as_ref().is_some_and(|v| v.get("method").is_none()) {
                                break Ok((new_session, value));
                            }
                        }
                        Err(_) => break Err(failed()),
                    }
                },
                Answer::Other(StatusCode::UNAUTHORIZED, _) if !renewed => {
                    renewed = true;
                    self.forget(&token).await;
                    continue;
                }
                Answer::Other(..) => Err(failed()),
            };
        }
    }
}

/// Reads one line of at most [`LINE_LIMIT`] bytes. `Ok(None)` at the end;
/// `Err(())` for a line over the limit, which is read past.
async fn read_line<R: AsyncBufRead + Unpin>(
    input: &mut R,
) -> std::io::Result<Option<Result<Vec<u8>, ()>>> {
    let mut line = Vec::new();
    let mut too_long = false;
    loop {
        let available = input.fill_buf().await?;
        if available.is_empty() {
            return Ok(if line.is_empty() && !too_long {
                None
            } else if too_long {
                Some(Err(()))
            } else {
                Some(Ok(line))
            });
        }
        let (part, ended) = match available.iter().position(|&b| b == b'\n') {
            Some(at) => (&available[..at], Some(at + 1)),
            None => (available, None),
        };
        if !too_long {
            if line.len() + part.len() > LINE_LIMIT {
                too_long = true;
                line = Vec::new();
            } else {
                line.extend_from_slice(part);
            }
        }
        let used = ended.unwrap_or(available.len());
        input.consume(used);
        if ended.is_some() {
            return Ok(Some(if too_long { Err(()) } else { Ok(line) }));
        }
    }
}

/// The environment's MCP endpoint from its delivery document: only
/// `<gateway URL>/mcp`, checked as `sekisho run` checks gateways (`https`,
/// or plain HTTP to this computer). An environment with no remote server
/// or agent has none.
pub fn endpoint_of(
    d: &sekisho_catalog::delivery::Delivery,
    env: &str,
) -> Result<ServerUrl, CliError> {
    if d.environment.as_str() != env || d.compute_revision() != d.revision {
        return Err(CliError::new(
            Exit::Refused,
            "the server's delivery document doesn't match its revision",
        ));
    }
    let Some(delivered) = &d.mcp else {
        return Err(CliError::new(
            Exit::Refused,
            format!("{env} has no MCP endpoint now: it has no remote MCP server or agent"),
        )
        .with_hint(format!("run `sekisho use {env}` to remove its entry")));
    };
    let gateway = crate::run::gateways(d, &[env.to_owned()])?
        .remove(env)
        .expect("one gateway per environment asked for");
    let url = ServerUrl::parse(&format!("{}/mcp", gateway.key()))
        .map_err(|e| CliError::new(Exit::Refused, format!("the server's gateway URL: {e}")))?;
    if delivered.url.trim_end_matches('/') != url.key() {
        return Err(CliError::new(
            Exit::Refused,
            "the delivered MCP endpoint isn't the environment's gateway's",
        ));
    }
    Ok(url)
}

/// Completes on Ctrl+C, or on SIGTERM on Unix.
pub async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = term.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// The list-changed notifications an `initialize` answer offers.
fn offered(answer: &serde_json::Value) -> Vec<&'static str> {
    let caps = &answer["result"]["capabilities"];
    [
        ("tools", "notifications/tools/list_changed"),
        ("prompts", "notifications/prompts/list_changed"),
        ("resources", "notifications/resources/list_changed"),
    ]
    .into_iter()
    .filter(|(kind, _)| caps[*kind]["listChanged"] == true)
    .map(|(_, method)| method)
    .collect()
}

/// Runs the bridge until `input` ends or `stop` completes; then ends the
/// session within 2 seconds.
pub async fn serve<R, W>(bridge: Bridge, input: R, output: W, stop: impl Future<Output = ()>)
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out, mut lines) = mpsc::channel::<String>(64);
    let writer = tokio::spawn(async move {
        let mut output = output;
        while let Some(line) = lines.recv().await {
            if output.write_all(line.as_bytes()).await.is_err()
                || output.write_all(b"\n").await.is_err()
                || output.flush().await.is_err()
            {
                break;
            }
        }
    });
    let inner = Arc::new(Inner {
        find: bridge.endpoint,
        fetch: bridge.tokens,
        tool: bridge.tool,
        log: bridge.log,
        http: OnceCell::new(),
        token: tokio::sync::Mutex::new(None),
        session: Mutex::new(Session::default()),
        restart: tokio::sync::Mutex::new(()),
        server_requests: Mutex::new(HashMap::new()),
        generation: watch::channel(0).0,
        out,
    });
    let mut tasks = JoinSet::new();
    tokio::select! {
        () = read_all(&inner, input, &mut tasks) => {}
        () = stop => {}
    }
    tasks.abort_all();
    // End the session, but don't wait on the server.
    let (session, version, _) = inner.snapshot();
    if let (Some(session), Some(http)) = (session, inner.http.get()) {
        let token = inner
            .token
            .lock()
            .await
            .as_ref()
            .map(|t| t.secret().to_owned());
        if let Some(token) = token {
            let sent = Sent {
                token: &token,
                session: Some(&session),
                version: version.as_deref(),
            };
            let _ = tokio::time::timeout(DELETE_WITHIN, http.delete(&sent)).await;
        }
    }
    drop(inner);
    let _ = tokio::time::timeout(Duration::from_millis(300), writer).await;
}

/// Reads the tool's messages until stdin ends.
async fn read_all<R: AsyncBufRead + Unpin>(
    inner: &Arc<Inner>,
    mut input: R,
    tasks: &mut JoinSet<()>,
) {
    // Set while an `initialize` is answered: later messages wait for it.
    let mut initializing: Option<watch::Receiver<bool>> = None;
    let mut get_stream = false;
    loop {
        let line = match read_line(&mut input).await {
            Ok(Some(line)) => line,
            Ok(None) | Err(_) => return,
        };
        let Ok(mut line) = line else {
            inner
                .write(error_line(
                    None,
                    codes::INVALID_REQUEST,
                    &format!("a message larger than {} MiB isn't sent", LINE_LIMIT >> 20),
                ))
                .await;
            continue;
        };
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let Ok(text) = String::from_utf8(line) else {
            inner
                .write(error_line(None, codes::PARSE, "the message isn't UTF-8"))
                .await;
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        if serde_json::from_str::<&RawValue>(&text).is_err() {
            inner
                .write(error_line(None, codes::PARSE, "the message isn't JSON"))
                .await;
            continue;
        }
        let envelope = match serde_json::from_str::<Envelope>(&text) {
            Ok(envelope) if text.trim_start().starts_with('{') => envelope,
            _ => {
                inner
                    .write(error_line(
                        None,
                        codes::INVALID_REQUEST,
                        "each line must be one JSON-RPC object; batches aren't sent",
                    ))
                    .await;
                continue;
            }
        };
        let id = envelope.id.map(|id| id.get().to_owned());
        let method = envelope.method.as_deref();
        if method == Some("server/discover") {
            if let Some(id) = &id {
                inner
                    .write(error_line(
                        Some(id),
                        codes::METHOD_NOT_FOUND,
                        "Method not found",
                    ))
                    .await;
            }
            continue;
        }
        let message = Bytes::from(text);
        if method == Some("initialize") {
            let (done, wait) = watch::channel(false);
            initializing = Some(wait);
            {
                let mut s = inner.session.lock().unwrap();
                *s = Session {
                    generation: s.generation,
                    initialize: Some(message.clone()),
                    ..Session::default()
                };
            }
            let inner = Arc::clone(inner);
            tasks.spawn(async move {
                let id = id.unwrap_or_else(|| "null".to_owned());
                initialize(&inner, &message, &id).await;
                let _ = done.send(true);
            });
            continue;
        }
        if let Some(wait) = initializing.as_mut() {
            let _ = wait.wait_for(|done| *done).await;
            initializing = None;
        }
        match (method, id) {
            (Some("notifications/initialized"), _) => {
                inner.session.lock().unwrap().initialized = Some(message.clone());
                if let Err(why) = inner.send(&message, None, false).await {
                    log_refused(inner, &why);
                }
                if !get_stream {
                    get_stream = true;
                    let inner = Arc::clone(inner);
                    tasks.spawn(async move { listen(&inner).await });
                }
            }
            (Some(_), Some(id)) => {
                let inner = Arc::clone(inner);
                tasks.spawn(async move {
                    if let Err(why) = inner.send(&message, Some(&id), false).await {
                        inner.write(why.line(&id)).await;
                    }
                });
            }
            (None, Some(id)) => {
                // The tool's reply to a server's request, unless that came in
                // a session since forgotten.
                let current = inner.snapshot().2;
                let came_in = inner.server_requests.lock().unwrap().remove(&id);
                if came_in.is_some_and(|g| g != current) {
                    inner.log(
                        Level::Info,
                        "dropped a reply to a request of a forgotten session",
                    );
                    continue;
                }
                let inner = Arc::clone(inner);
                tasks.spawn(async move {
                    if let Err(why) = inner.send(&message, None, false).await {
                        log_refused(&inner, &why);
                    }
                });
            }
            (_, None) => {
                let inner = Arc::clone(inner);
                tasks.spawn(async move {
                    if let Err(why) = inner.send(&message, None, false).await {
                        log_refused(&inner, &why);
                    }
                });
            }
        }
    }
}

fn log_refused(inner: &Inner, why: &Refused) {
    match why {
        Refused::SignIn(_) => inner.log(Level::Error, "a notification wasn't sent: sign in again"),
        Refused::MayHaveRun(_) | Refused::Other(_) => {
            inner.log(Level::Error, "a notification wasn't sent")
        }
    }
}

/// Sends the tool's `initialize`; its answer's version and offers are kept
/// as it is passed on.
async fn initialize(inner: &Arc<Inner>, message: &Bytes, id: &str) {
    if let Err(why) = inner.send(message, Some(id), true).await {
        inner.write(why.line(id)).await;
    }
}

/// The GET stream: opened after `notifications/initialized`, opened again
/// after a drop (1 s, doubling to 30 s, or the stream's `retry`), and for
/// each new session. A 405 means the server has none.
async fn listen(inner: &Arc<Inner>) {
    let mut generations = inner.generation.subscribe();
    let mut wait = FIRST_WAIT;
    let mut renewed = false;
    loop {
        let Ok(http) = inner.http().await else {
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(LONGEST_WAIT);
            continue;
        };
        let (session, version, generation) = inner.snapshot();
        let Some(session) = session else {
            let _ = generations.changed().await;
            continue;
        };
        let token = match inner.token(&http).await {
            Ok(token) => token,
            Err(_) => {
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(LONGEST_WAIT);
                continue;
            }
        };
        let sent = Sent {
            token: &token,
            session: Some(&session),
            version: version.as_deref(),
        };
        let mut retry = None;
        match http.get(&sent).await {
            Ok(Answer::Stream(mut stream)) => {
                inner.log(Level::Debug, "the GET stream is open");
                renewed = false;
                wait = FIRST_WAIT;
                loop {
                    tokio::select! {
                        event = stream.next() => match event {
                            Ok(event) => { inner.pass_on(&event.data, generation).await; }
                            Err(_) => break,
                        },
                        _ = generations.changed() => break,
                    }
                }
                retry = stream.retry();
                inner.log(Level::Debug, "the GET stream closed");
                if inner.snapshot().2 != generation {
                    continue;
                }
            }
            Ok(Answer::Other(StatusCode::METHOD_NOT_ALLOWED, _)) => {
                inner.log(Level::Debug, "the server offers no GET stream");
                return;
            }
            Ok(Answer::Other(StatusCode::UNAUTHORIZED, _)) => {
                inner.forget(&token).await;
                if !renewed {
                    renewed = true;
                    continue;
                }
            }
            Ok(Answer::Other(StatusCode::NOT_FOUND, _)) => {
                if inner.start_again(&http, generation).await.is_ok() {
                    continue;
                }
            }
            Ok(_) | Err(_) => {}
        }
        let pause = retry.map_or(wait, Duration::from_millis);
        tokio::select! {
            () = tokio::time::sleep(pause) => {}
            _ = generations.changed() => {}
        }
        wait = (wait * 2).min(LONGEST_WAIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_keeps_every_byte_but_line_breaks() {
        let json = "{\"a\":\n  12345678901234567890123,\r\n \"s\":\"x\\ny é\"}";
        assert_eq!(
            one_line(json),
            "{\"a\":   12345678901234567890123,   \"s\":\"x\\ny é\"}"
        );
    }

    #[test]
    fn ids_match_as_written_or_as_values() {
        assert!(same_id("1", "1"));
        assert!(same_id("\"a\"", " \"a\""));
        assert!(!same_id("1", "\"1\""));
        assert!(same_id(
            "123456789012345678901234567890",
            "123456789012345678901234567890"
        ));
    }

    #[test]
    fn the_list_changes_offered() {
        let answer = serde_json::json!({"result": {"capabilities": {
            "tools": {"listChanged": true},
            "prompts": {"listChanged": false},
            "resources": {"subscribe": true, "listChanged": true},
        }}});
        assert_eq!(
            offered(&answer),
            [
                "notifications/tools/list_changed",
                "notifications/resources/list_changed"
            ]
        );
    }

    #[tokio::test]
    async fn lines_over_the_limit_are_read_past() {
        let mut big = vec![b'x'; LINE_LIMIT + 1];
        big.extend_from_slice(b"\n{}\n");
        let mut input = tokio::io::BufReader::new(&big[..]);
        assert_eq!(read_line(&mut input).await.unwrap(), Some(Err(())));
        assert_eq!(
            read_line(&mut input).await.unwrap(),
            Some(Ok(b"{}".to_vec()))
        );
        assert_eq!(read_line(&mut input).await.unwrap(), None);
    }
}
