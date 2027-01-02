//! What the stream hook counted of each answer, kept until the request is
//! charged.
//!
//! The stream hook opens a tally when a request starts and hands its ID to
//! agentgateway as ext_proc dynamic metadata; the spend descriptors carry it
//! back as `extproc.sekisho_request`. The hook adds the tokens of the answer
//! text it relays to the client and finishes the tally when the stream ends,
//! however it ends. The text of an answer that comes whole, as one JSON body,
//! is counted at its end, unless its headers came with the provider's count.
//!
//! agentgateway (v1.7.0 and v1.8.1) reports a request's usage to the
//! rate-limit service when the provider's usage arrives, and never for a
//! stream that ends before it. So each request's start is recorded here
//! (key, model and prompt count), from what agentgateway tells the stream
//! hook and from its request-side rate-limit call, and the tally is watched:
//! one that ends with no report is charged an estimate, and a report that
//! comes after that estimate is refused, so each request is charged once.
//!
//! Tallies live in this process. When a request's stream hook and its report
//! reach different replicas, a complete report is charged where it comes, and
//! the replica that relayed the answer charges any other request. A request's
//! ID begins with that replica's, so the others know whose it is. The
//! database takes each ID once, whoever comes first.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rand::TryRng;
use rand::rngs::SysRng;
use sekisho_core::audit::{Actor, EnvRef};
use sekisho_core::coding_tool::ToolInfo;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::EnvName;
use sekisho_core::pricing::{PartSpend, PromptTokens};
use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use time::OffsetDateTime;
use tokio::sync::Notify;

use crate::ratelimit::{Payer, is_error};
use crate::tokens::count_text;

/// A tally nobody watches, untouched for this long, is dropped: no charge
/// came for it. Measured from the last change, so a long stream keeps it.
/// An estimated request's ID is remembered this long, so a report after the
/// estimate is refused here; the database refuses a later one.
pub const KEEP: Duration = Duration::from_secs(10 * 60);

/// A watched stream that changes nothing for this long is taken as stalled
/// and estimated as it stands. Requests run for minutes, not an hour, so a
/// live one (a long answer, or a slow non-streaming one) is never cut short
/// and its report is charged.
pub const STALLED: Duration = Duration::from_secs(60 * 60);

/// A finished tally that no rate-limit call ever started (count_tokens, a
/// path that isn't a model call) is dropped this long after its end. The
/// request-side call comes before the provider is even asked, so a minute
/// is far more than it needs.
const UNCLAIMED: Duration = Duration::from_secs(60);

/// How often [`Tallies::open`] looks for tallies to drop.
const SWEEP_EVERY: Duration = Duration::from_secs(60);

/// How much of an answer is kept in memory. A longer line is not an answer
/// event (those are a few hundred bytes) and is skipped. Of a longer whole
/// answer the start is kept: as text, over 200,000 tokens of English, more
/// than a model writes in one answer.
const MAX_LINE: usize = 1 << 20;

/// How much of a request's ID names the replica that relays it.
pub(crate) const REPLICA_DIGITS: usize = 8;

/// What the stream hook saw of one answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// The answer's HTTP status, once its headers arrived. agentgateway's
    /// own error answers (an unreachable provider) never get one.
    pub status: Option<u16>,
    /// The `o200k` count of the answer text relayed to the client, before
    /// any model's scaling.
    pub answer_o200k: u64,
    /// The provider's counts, from its own usage events in the stream or from
    /// a whole answer.
    pub usage: ProviderUsage,
}

/// The counts a provider reports in its own stream: the prompt's near the
/// start (Anthropic, Gemini) or with the output at the end (OpenAI), and the
/// output's at the end, or so far with every chunk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProviderUsage {
    pub prompt: Option<PromptTokens>,
    /// The answer's token count, as last given.
    pub output: Option<u64>,
    /// The output count in Anthropic's `message_start`. agentgateway
    /// reports it as the output when a stream ends without `message_delta`
    /// (the provider failed mid-answer), so a report of it is stale.
    pub start_output: Option<u64>,
    /// The answer reached its end, so the counts are its last ones. Gemini
    /// and some hosts send the counts so far with every chunk.
    pub finished: bool,
}

impl ProviderUsage {
    /// Takes the counts of one usage event, after `finished` is set for it. A
    /// prompt count of 0 is none. An output count of 0 is one only where the
    /// prompt was counted: in an answer it translated, agentgateway writes
    /// zeros all through for a provider that counted nothing.
    fn count(&mut self, prompt: PromptTokens, output: Option<u64>) {
        if prompt.input > 0 {
            self.prompt = Some(prompt);
        }
        match output {
            None => {}
            // Tokens don't go away: this isn't the final count, and the one
            // before it is only the count so far.
            Some(0) if self.output.is_some_and(|so_far| so_far > 0) => self.finished = false,
            Some(0) if self.prompt.is_none() => {}
            Some(_) => self.output = output,
        }
    }
}

/// What agentgateway reported of a request that has no output count yet:
/// whom to charge, for which model, and the prompt (or, from a response-side
/// call without the output count, every count it had).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    /// Whom the request is charged to.
    pub payer: Payer,
    pub env: EnvName,
    pub model: String,
    pub prompt: PromptTokens,
    /// The output count of a report that wasn't complete: the answer has at
    /// least as many.
    pub output: Option<u64>,
    /// What agentgateway's catalog made of the counts here, and its parts, if
    /// it has a price. It goes by the model that answered, so it can know one
    /// that Sekisho doesn't find by the name asked for.
    pub catalog: Option<(MicroUsd, PartSpend)>,
    /// The answer's status, if it was reported with one (a buffered answer's).
    /// The stream hook may be cut off before it sees any.
    pub status: Option<u16>,
    /// The counts came from a response-side call (the provider's, through
    /// agentgateway), which a request-side prompt count never replaces.
    pub from_response: bool,
    /// Who and what the record of the call names. The first start's stays:
    /// it is how things were when the request began.
    pub context: CallContext,
}

/// What the record of a model call says besides its figures (D364): read
/// when Sekisho first hears of the request, since a name, a label or the
/// environment itself may change while an answer streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallContext {
    pub occurred_at: OffsetDateTime,
    pub actor: Actor,
    pub environment: EnvRef,
    /// The environment's labels.
    pub labels: Value,
    pub tool: ToolInfo,
    pub user_agent: Option<String>,
    pub trace_id: Option<String>,
}

/// What [`Tallies::start`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recorded {
    /// The request's first start: the caller watches it
    /// ([`Tallies::unreported`]).
    First,
    /// A later one, whose counts replaced the earlier ones.
    Again,
    /// The request was already charged an estimate.
    Estimated,
    /// No tally here for this ID.
    Unknown,
}

struct Entry {
    tally: Tally,
    /// Its usage is what agentgateway counted of a whole answer.
    counted: bool,
    finished: bool,
    start: Option<Start>,
    touched: Instant,
    /// Wakes this tally's waiters when it finishes or is taken; each tally
    /// has its own, so one stream's end wakes only its own watcher.
    changed: Arc<Notify>,
}

impl Entry {
    /// Wakes its waiters as it is taken out of the book.
    fn taken(self) -> Self {
        self.changed.notify_waiters();
        self
    }
}

struct Book {
    entries: HashMap<String, Entry>,
    /// IDs charged an estimate, so a later report is refused.
    estimated: HashMap<String, Instant>,
    swept: Instant,
}

struct Inner {
    /// This Sekisho, as the first 8 hex digits of its random ID.
    replica: String,
    book: Mutex<Book>,
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
}

/// Every request's tally, shared by the stream hook and the rate-limit
/// service. Cloning shares it.
#[derive(Clone)]
pub struct Tallies(Arc<Inner>);

impl Default for Tallies {
    fn default() -> Self {
        Self::new()
    }
}

/// How [`Tallies::until`] ended.
enum Until {
    Done,
    Gone,
    TimedOut,
}

impl Tallies {
    pub fn new() -> Self {
        Self::with_clock(Arc::new(Instant::now))
    }

    /// Tallies whose ages are measured by `clock`, for tests.
    pub fn with_clock(clock: Arc<dyn Fn() -> Instant + Send + Sync>) -> Self {
        let now = clock();
        let mut replica = request_id();
        replica.truncate(REPLICA_DIGITS);
        Self(Arc::new(Inner {
            replica,
            book: Mutex::new(Book {
                entries: HashMap::new(),
                estimated: HashMap::new(),
                swept: now,
            }),
            clock,
        }))
    }

    /// What the IDs of the requests relayed here begin with, which tells
    /// other Sekishos whose they are.
    pub fn replica(&self) -> &str {
        &self.0.replica
    }

    /// Opens a tally for a new request and returns its ID: 32 lowercase hex
    /// characters, this Sekisho's and then random ones, so a client can't
    /// guess another request's.
    pub fn open(&self) -> String {
        let id = format!("{}{}", self.0.replica, &request_id()[REPLICA_DIGITS..]);
        let now = (self.0.clock)();
        let mut book = self.book();
        if now.saturating_duration_since(book.swept) >= SWEEP_EVERY {
            let within = |at: &Instant, limit| now.saturating_duration_since(*at) < limit;
            // A watched tally is its watcher's to take; this only catches one
            // whose watcher is gone.
            book.entries.retain(|_, e| {
                let limit = match (&e.start, e.finished) {
                    (Some(_), _) => STALLED + KEEP,
                    (None, true) => UNCLAIMED,
                    (None, false) => KEEP,
                };
                let keep = within(&e.touched, limit);
                if !keep {
                    e.changed.notify_waiters();
                }
                keep
            });
            book.estimated.retain(|_, at| within(at, KEEP));
            book.swept = now;
        }
        book.entries.insert(
            id.clone(),
            Entry {
                tally: Tally::default(),
                counted: false,
                finished: false,
                start: None,
                touched: now,
                changed: Arc::new(Notify::new()),
            },
        );
        id
    }

    /// Records the answer's HTTP status.
    pub fn set_status(&self, id: &str, status: u16) {
        self.touch(id, |e| e.tally.status = Some(status));
    }

    /// Whether the text of `id`'s answer may decide its charge, once its
    /// headers came: not an error's, nor one's whose last count is known or
    /// which is already charged. Counting an answer that comes whole means
    /// keeping it until then.
    pub fn wants_text(&self, id: &str) -> bool {
        self.book().entries.get(id).is_some_and(|e| {
            let (tally, usage) = (&e.tally, &e.tally.usage);
            let counted = usage.finished && usage.output.is_some_and(|output| output > 0);
            !counted && !tally.status.is_some_and(is_error)
        })
    }

    /// Records the provider's counts from its answer. Those agentgateway gave
    /// of a whole one stay: it reads more than the client's format has fields
    /// for, such as cache writes in Chat Completions.
    pub fn set_usage(&self, id: &str, usage: ProviderUsage) {
        self.touch(id, |e| {
            if !e.counted {
                e.tally.usage = usage;
            }
        });
    }

    /// Records what agentgateway had counted when the answer's headers came:
    /// of an answer that comes whole the provider's counts, the output among
    /// them, and of a stream only its own count of the prompt.
    pub fn counted(&self, id: &str, prompt: PromptTokens, output: Option<u64>) {
        let known = (prompt.input > 0).then_some(prompt);
        self.touch(id, |e| match (output, &mut e.start) {
            (Some(output), _) => {
                e.counted = true;
                e.tally.usage = ProviderUsage {
                    prompt: known,
                    output: Some(output),
                    start_output: None,
                    finished: true,
                };
            }
            (None, Some(start)) if !start.from_response => {
                start.prompt = known.unwrap_or(start.prompt);
            }
            (None, _) => {}
        });
    }

    /// Adds `tokens` of relayed answer text.
    pub fn add(&self, id: &str, tokens: u64) {
        self.touch(id, |e| {
            e.tally.answer_o200k = e.tally.answer_o200k.saturating_add(tokens);
        });
    }

    /// Marks the tally complete: its stream has ended.
    pub fn finish(&self, id: &str) {
        self.touch(id, |e| {
            e.finished = true;
            e.changed.notify_waiters();
        });
    }

    /// Drops a tally nobody will read.
    pub fn discard(&self, id: &str) {
        self.book().entries.remove(id).map(Entry::taken);
    }

    /// Records what agentgateway reported of a request without its output
    /// count. A later record replaces an earlier one's counts, except that
    /// a request-side prompt count never replaces a response-side call's.
    pub fn start(&self, id: &str, mut start: Start) -> Recorded {
        let now = (self.0.clock)();
        let mut book = self.book();
        if book.estimated.contains_key(id) {
            return Recorded::Estimated;
        }
        let Some(entry) = book.entries.get_mut(id) else {
            return Recorded::Unknown;
        };
        entry.touched = now;
        if start.from_response {
            // Whoever waits for a report has it.
            entry.changed.notify_waiters();
        }
        match entry.start.take() {
            None => {
                entry.start = Some(start);
                Recorded::First
            }
            Some(recorded) => {
                // A call that came without a prompt count replaces nothing.
                let better =
                    start.from_response || (!recorded.from_response && start.prompt.input > 0);
                entry.start = Some(if better {
                    if start.prompt.input == 0 {
                        start.prompt = recorded.prompt;
                    }
                    start.context = recorded.context;
                    start
                } else {
                    recorded
                });
                Recorded::Again
            }
        }
    }

    /// Whether a report's `output` is only the stream's `message_start`
    /// count: the stream showed no final count, and agentgateway reported
    /// the start's as the output. For a gateway whose config doesn't yet have
    /// it say whether the answer finished.
    pub fn stale(&self, id: &str, output: u64) -> bool {
        self.book().entries.get(id).is_some_and(|e| {
            e.tally.usage.output.is_none() && e.tally.usage.start_output == Some(output)
        })
    }

    /// agentgateway reported the request's usage: takes its tally, with the
    /// request's start, if there is one here. `None` when Sekisho already
    /// charged the request an estimate: the report must not be charged too.
    pub fn reported(&self, id: &str) -> Option<(Option<Start>, Tally)> {
        let mut book = self.book();
        if book.estimated.contains_key(id) {
            return None;
        }
        let entry = book.entries.remove(id).map(Entry::taken);
        Some(entry.map_or_else(Default::default, |e| (e.start, e.tally)))
    }

    /// For a request agentgateway may never report: waits until its stream
    /// ends, then up to `grace` for a report, then takes the tally to charge
    /// an estimate, remembering that it did. agentgateway reports a request
    /// once, so after a report that wasn't complete there is nothing to wait
    /// for. A stream that changes nothing for `quiet` is taken as stalled.
    /// `None` when a report took the tally first, or the request has no
    /// start.
    pub async fn unreported(
        &self,
        id: &str,
        grace: Duration,
        quiet: Duration,
    ) -> Option<(Start, Tally)> {
        loop {
            match self
                .until(id, self.quiet_left(id, quiet)?, |e| e.finished)
                .await
            {
                Until::Gone => return None,
                Until::Done => {
                    let reported = |e: &Entry| e.start.as_ref().is_some_and(|s| s.from_response);
                    if let Until::Gone = self.until(id, grace, reported).await {
                        return None; // reported in the grace
                    }
                    break;
                }
                // Text kept coming: wait on from its last change.
                Until::TimedOut if !self.quiet_left(id, quiet)?.is_zero() => {}
                Until::TimedOut => {
                    tracing::warn!(
                        request = id,
                        "a stream changed nothing for {quiet:?}: estimating it as it stands"
                    );
                    break;
                }
            }
        }
        let now = (self.0.clock)();
        let mut book = self.book();
        let entry = book.entries.remove(id)?.taken();
        let start = entry.start?;
        book.estimated.insert(id.to_owned(), now);
        Some((start, entry.tally))
    }

    /// The tally once its stream has ended, removed so it is read only once.
    /// `None` for an unknown ID, or when the stream hasn't ended within
    /// `timeout`.
    pub async fn wait(&self, id: &str, timeout: Duration) -> Option<Tally> {
        match self.until(id, timeout, |e| e.finished).await {
            Until::Done => self.book().entries.remove(id).map(|e| e.taken().tally),
            Until::Gone | Until::TimedOut => None,
        }
    }

    /// How much longer `id`'s tally may stay unchanged before it counts as
    /// stalled. `None` when it is gone.
    fn quiet_left(&self, id: &str, quiet: Duration) -> Option<Duration> {
        let now = (self.0.clock)();
        let touched = self.book().entries.get(id)?.touched;
        Some(quiet.saturating_sub(now.saturating_duration_since(touched)))
    }

    /// Waits until `id`'s tally is `done`, is gone, or `timeout` passes.
    async fn until(&self, id: &str, timeout: Duration, done: impl Fn(&Entry) -> bool) -> Until {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let Some(signal) = self.book().entries.get(id).map(|e| Arc::clone(&e.changed)) else {
                return Until::Gone;
            };
            // Registered before looking, so a change in between still wakes us.
            let changed = signal.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            match self.book().entries.get(id) {
                None => return Until::Gone,
                Some(entry) if done(entry) => return Until::Done,
                Some(_) => {}
            }
            if tokio::time::timeout_at(deadline, changed).await.is_err() {
                return Until::TimedOut;
            }
        }
    }

    fn touch(&self, id: &str, change: impl FnOnce(&mut Entry)) {
        let now = (self.0.clock)();
        if let Some(entry) = self.book().entries.get_mut(id) {
            change(entry);
            entry.touched = now;
        }
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        // A panic elsewhere can't leave an entry half-written: keep going.
        self.0.book.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Reads the answer text out of an answer, chunk by chunk, in whichever format
/// the client speaks: streamed (server-sent events), or whole (one JSON body).
#[derive(Default)]
pub struct AnswerText {
    /// Whether the answer comes whole, which its first byte tells.
    whole: Option<bool>,
    /// The unfinished line from the chunks so far, or the whole answer's first
    /// [`MAX_LINE`] bytes.
    line: Vec<u8>,
    /// The unfinished line grew past [`MAX_LINE`]: skip to its end.
    overlong: bool,
    /// The provider's counts from the usage events so far.
    usage: ProviderUsage,
}

impl AnswerText {
    /// The `o200k` count of the answer text in the events this chunk
    /// completes. An event split across chunks is counted once, when its
    /// line ends. A whole answer is counted by [`AnswerText::end`].
    pub fn push(&mut self, chunk: &[u8]) -> u64 {
        if self.whole.is_none() {
            let first = chunk.iter().find(|b| !b.is_ascii_whitespace());
            self.whole = first.map(|&b| b == b'{');
        }
        if self.whole == Some(true) {
            let room = MAX_LINE - self.line.len();
            self.line.extend_from_slice(&chunk[..room.min(chunk.len())]);
            return 0;
        }
        let mut tokens = 0u64;
        let mut rest = chunk;
        while let Some(end) = rest.iter().position(|&b| b == b'\n') {
            let (head, tail) = (&rest[..end], &rest[end + 1..]);
            rest = tail;
            if std::mem::take(&mut self.overlong) {
                continue;
            }
            let line = if self.line.is_empty() {
                head
            } else {
                self.line.extend_from_slice(head);
                &self.line
            };
            tokens = tokens.saturating_add(read_line(line, &mut self.usage));
            self.line.clear();
        }
        if !self.overlong {
            self.line.extend_from_slice(rest);
            if self.line.len() > MAX_LINE {
                self.line = Vec::new();
                self.overlong = true;
            }
        }
        tokens
    }

    /// The answer has ended: the `o200k` count of a whole one's text, as far
    /// as it came. Its usage, if it is all here, is read too.
    pub fn end(&mut self) -> u64 {
        let body = std::mem::take(&mut self.line);
        if self.whole != Some(true) {
            return 0;
        }
        whole_usage(&body, &mut self.usage);
        let mut tokens = 0u64;
        whole_text(&body, &mut |text| {
            tokens = tokens.saturating_add(count_text(text));
        });
        tokens
    }

    /// The provider's counts from the usage events read so far.
    pub fn usage(&self) -> ProviderUsage {
        self.usage
    }
}

/// The answer tokens of one SSE line, a `data:` line holding an answer
/// event; a usage event's counts go into `usage`.
fn read_line(line: &[u8], usage: &mut ProviderUsage) -> u64 {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let Some(data) = line.strip_prefix(b"data:") else {
        return 0; // `event:`, comments, blank lines
    };
    let data = data.strip_prefix(b" ").unwrap_or(data);
    let Ok(event) = serde_json::from_slice::<Value>(data) else {
        return 0; // `[DONE]`
    };
    provider_usage(&event, usage);
    let mut tokens = 0u64;
    answer_text(&event, &mut |text| {
        tokens = tokens.saturating_add(count_text(text));
    });
    tokens
}

/// An ID for a request, 32 lowercase hex digits.
pub(crate) fn request_id() -> String {
    let mut bytes = [0u8; 16];
    SysRng
        .try_fill_bytes(&mut bytes)
        .expect("the operating system's random number generator failed");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads a provider's usage event into `usage`. A cache count the event
/// doesn't give stays unknown.
fn provider_usage(event: &Value, usage: &mut ProviderUsage) {
    let count = |value: &Value| value.as_u64().unwrap_or(0);
    let prompt = |input: &Value, cache_read: &Value| PromptTokens {
        input: count(input),
        cache_read: cache_read.as_u64(),
        cache_write: None,
    };
    // Anthropic: uncached input plus cache reads and writes.
    let anthropic = |u: &Value| {
        let (cache_read, cache_write) = (
            u["cache_read_input_tokens"].as_u64(),
            u["cache_creation_input_tokens"].as_u64(),
        );
        PromptTokens {
            input: count(&u["input_tokens"]) + cache_read.unwrap_or(0) + cache_write.unwrap_or(0),
            cache_read,
            cache_write,
        }
    };
    match event["type"].as_str() {
        Some("message_start") => {
            let u = &event["message"]["usage"];
            let prompt = anthropic(u);
            if prompt.input > 0 {
                usage.start_output = u["output_tokens"].as_u64();
            }
            usage.count(prompt, None);
        }
        Some("message_delta") if event["usage"].is_object() => {
            let u = &event["usage"];
            usage.finished = true;
            usage.count(anthropic(u), u["output_tokens"].as_u64());
        }
        // A whole answer.
        Some("message") => {
            let u = &event["usage"];
            usage.count(anthropic(u), u["output_tokens"].as_u64());
        }
        _ => {}
    }
    // OpenAI Responses: input with its cached part, output with reasoning.
    let response = match event["type"].as_str() {
        Some("response.completed" | "response.incomplete") => &event["response"],
        _ if event["object"] == "response" => event, // a whole answer
        _ => &Value::Null,
    };
    if !response.is_null() {
        let u = &response["usage"];
        let cached = &u["input_tokens_details"]["cached_tokens"];
        usage.finished = true;
        usage.count(
            prompt(&u["input_tokens"], cached),
            u["output_tokens"].as_u64(),
        );
    }
    // OpenAI chat: a finish reason, then a chunk with the usage and no choice.
    // Some hosts put the usage in the chunk that finishes, or in every one.
    let choices = event["choices"].as_array();
    if choices.is_some_and(|c| c.iter().any(|c| c["finish_reason"].is_string())) {
        usage.finished = true;
    }
    let u = &event["usage"];
    if u["prompt_tokens"].is_u64() {
        let cached = &u["prompt_tokens_details"]["cached_tokens"];
        if choices.is_some_and(Vec::is_empty) {
            usage.finished = true;
        }
        usage.count(
            prompt(&u["prompt_tokens"], cached),
            u["completion_tokens"].as_u64(),
        );
    }
    // Gemini: in every chunk; the output is final once a candidate finished.
    let u = &event["usageMetadata"];
    if u.is_object() {
        let finished = event["candidates"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c["finishReason"].is_string()));
        usage.finished |= finished;
        let output = count(&u["candidatesTokenCount"]) + count(&u["thoughtsTokenCount"]);
        usage.count(
            prompt(&u["promptTokenCount"], &u["cachedContentTokenCount"]),
            (finished || output > 0).then_some(output),
        );
    }
}

/// Reads the provider's counts in a whole answer into `usage`. One that isn't
/// complete gives none.
fn whole_usage(body: &[u8], usage: &mut ProviderUsage) {
    /// What [`provider_usage`] reads of it; the rest isn't kept.
    #[derive(Deserialize)]
    struct Counts {
        #[serde(default)]
        r#type: Value,
        #[serde(default)]
        object: Value,
        #[serde(default)]
        usage: Value,
        #[serde(default, rename = "usageMetadata")]
        usage_metadata: Value,
    }
    let Ok(counts) = serde_json::from_slice::<Counts>(body) else {
        return;
    };
    usage.finished = true;
    let answer = serde_json::json!({
        "type": counts.r#type,
        "object": counts.object,
        "usage": counts.usage,
        "usageMetadata": counts.usage_metadata,
        // Nothing follows, so Gemini's counts are its last, also of a prompt
        // it blocked.
        "candidates": [{ "finishReason": "STOP" }],
    });
    provider_usage(&answer, usage);
}

/// Calls `found` with each piece of answer text in a whole answer: the text
/// that [`answer_text`] finds in a stream of it. Of an answer cut short, with
/// what came of it, but for a piece of JSON that isn't all there.
fn whole_text(body: &[u8], found: &mut dyn FnMut(&str)) {
    let body = match std::str::from_utf8(body) {
        Ok(body) => body,
        Err(error) => std::str::from_utf8(&body[..error.valid_up_to()]).unwrap_or_default(),
    };
    // The quote ends a string that was cut, which is then read like any other.
    // After a complete answer it is never looked at.
    let body = format!("{}\"", without_cut_escape(body));
    let at = At::Answer;
    // An error is where the answer was cut. What came before it was found.
    let _ = Reader { at, found }.deserialize(&mut serde_json::Deserializer::from_str(&body));
}

/// `json` without the escape it was cut in, if it was: `\`, `\u12`, or the
/// first half of a surrogate pair.
fn without_cut_escape(json: &str) -> &str {
    let mut json = json;
    while let Some(at) = json.rfind('\\') {
        let (before, escape) = json.split_at(at);
        // After an odd number of others, it is the second of an escaped one.
        let others = before.len() - before.trim_end_matches('\\').len();
        let cut = match escape.as_bytes() {
            _ if others % 2 == 1 => false,
            [_] => true,
            [_, b'u', digits @ ..] if digits.len() < 4 => true,
            [
                _,
                b'u',
                b'd' | b'D',
                b'8' | b'9' | b'a' | b'b' | b'A' | b'B',
                _,
                _,
            ] => true,
            _ => false,
        };
        if !cut {
            break;
        }
        json = before;
    }
    json
}

/// A place in a whole answer that leads to text. A list is the place of what
/// is in it.
#[derive(Clone, Copy)]
enum At {
    Answer,
    Choice,
    Message,
    Call,
    Function,
    Block,
    Item,
    Output,
    Action,
    Operation,
    Candidate,
    Content,
    Part,
    FunctionCall,
    Text,
    /// An object whose JSON is the text.
    Json,
}

impl At {
    /// Where `field` of an object here leads, if to text.
    fn field(self, field: &str) -> Option<Self> {
        Some(match (self, field) {
            // OpenAI chat.
            (Self::Answer, "choices") => Self::Choice,
            (Self::Choice, "message") => Self::Message,
            (Self::Message, "content" | "reasoning_content" | "reasoning") => Self::Text,
            (Self::Message, "tool_calls") => Self::Call,
            (Self::Call, "function") => Self::Function,
            (Self::Function, "arguments") => Self::Text,
            // Anthropic.
            (Self::Answer, "content") => Self::Block,
            (Self::Block, "text" | "thinking") => Self::Text,
            (Self::Block, "input") => Self::Json,
            // OpenAI Responses: what its `*.delta` events give of each item.
            (Self::Answer, "output") => Self::Item,
            (Self::Item, "content" | "summary") => Self::Output,
            (Self::Output, "text" | "refusal") => Self::Text,
            (Self::Item, "arguments" | "input" | "code") => Self::Text,
            (Self::Item, "action") => Self::Action,
            (Self::Action, "commands") => Self::Text,
            (Self::Item, "operation") => Self::Operation,
            (Self::Operation, "diff") => Self::Text,
            // Gemini.
            (Self::Answer, "candidates") => Self::Candidate,
            (Self::Candidate, "content") => Self::Content,
            (Self::Content, "parts") => Self::Part,
            (Self::Part, "text") => Self::Text,
            (Self::Part, "functionCall") => Self::FunctionCall,
            (Self::FunctionCall, "args") => Self::Json,
            _ => return None,
        })
    }
}

/// Hands the text at and below `at` to `found` as it is read, so that none of
/// it waits for the end of the answer, which may be missing.
struct Reader<'f> {
    at: At,
    found: &'f mut dyn FnMut(&str),
}

impl<'de> DeserializeSeed<'de> for Reader<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        if !matches!(self.at, At::Json) {
            return from.deserialize_any(self);
        }
        let value = Value::deserialize(from)?;
        // Anthropic streams no text for a call without arguments.
        if value.as_object().is_some_and(|o| !o.is_empty()) {
            (self.found)(&value.to_string());
        }
        Ok(())
    }
}

impl<'de> Visitor<'de> for Reader<'_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("any JSON")
    }

    fn visit_str<E>(self, text: &str) -> Result<(), E> {
        if matches!(self.at, At::Text) && !text.is_empty() {
            (self.found)(text);
        }
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(field) = map.next_key::<String>()? {
            match self.at.field(&field) {
                Some(at) => map.next_value_seed(Reader {
                    at,
                    found: &mut *self.found,
                })?,
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        let at = self.at;
        while list
            .next_element_seed(Reader {
                at,
                found: &mut *self.found,
            })?
            .is_some()
        {}
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
}

/// Calls `found` with each piece of answer text in one event. Usage and
/// bookkeeping events hold none. [`At::field`] says where the same text is in
/// a whole answer: keep the two alike.
fn answer_text(event: &Value, found: &mut dyn FnMut(&str)) {
    match &event["delta"] {
        // Anthropic: text, thinking and tool input.
        delta @ Value::Object(_) => {
            for field in ["text", "thinking", "partial_json"] {
                emit(&delta[field], found);
            }
        }
        // OpenAI Responses: every `*.delta` event's text.
        delta @ Value::String(_)
            if event["type"]
                .as_str()
                .is_some_and(|t| t.ends_with(".delta")) =>
        {
            emit(delta, found);
        }
        _ => {}
    }
    // OpenAI chat: content, reasoning (`reasoning_content`, or `reasoning`
    // from OpenRouter and vLLM) and tool arguments.
    for choice in event["choices"].as_array().into_iter().flatten() {
        let delta = &choice["delta"];
        for field in ["content", "reasoning_content", "reasoning"] {
            emit(&delta[field], found);
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            emit(&call["function"]["arguments"], found);
        }
    }
    // Gemini: text parts and function-call arguments as compact JSON.
    for candidate in event["candidates"].as_array().into_iter().flatten() {
        for part in candidate["content"]["parts"]
            .as_array()
            .into_iter()
            .flatten()
        {
            emit(&part["text"], found);
            let args = &part["functionCall"]["args"];
            if !args.is_null() {
                found(&args.to_string());
            }
        }
    }
}

/// Passes `value` on when it is a non-empty string.
fn emit(value: &Value, found: &mut dyn FnMut(&str)) {
    if let Some(text) = value.as_str().filter(|s| !s.is_empty()) {
        found(text);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use sekisho_core::coding_tool::ToolName;
    use sekisho_core::keys::EnvKeyId;
    use sekisho_core::names::EnvName;

    use super::*;
    use crate::tokens::count_text;

    fn start(prompt: u64) -> Start {
        Start {
            payer: Payer {
                person: uuid::Uuid::nil(),
                key: EnvKeyId::parse("aaaaaaaaaaaa"),
            },
            env: EnvName::parse("data-team").unwrap(),
            model: "gpt-priced".into(),
            prompt: PromptTokens {
                input: prompt,
                ..PromptTokens::default()
            },
            output: None,
            catalog: None,
            status: None,
            from_response: false,
            context: context("ada"),
        }
    }

    fn context(name: &str) -> CallContext {
        CallContext {
            occurred_at: OffsetDateTime::UNIX_EPOCH,
            actor: Actor::person(uuid::Uuid::nil(), name),
            environment: EnvRef {
                id: uuid::Uuid::nil(),
                name: "data-team".into(),
            },
            labels: Value::Null,
            tool: ToolInfo {
                name: ToolName::Unknown,
                version: None,
                session: None,
            },
            user_agent: None,
            trace_id: None,
        }
    }

    fn event(json: &str) -> Vec<u8> {
        format!("data: {json}\n\n").into_bytes()
    }

    #[test]
    fn each_format_yields_its_answer_text() {
        let cases = [
            // Anthropic: text, thinking and tool input.
            (
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello there"}}"#,
                "Hello there",
            ),
            (
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Let me think it over"}}"#,
                "Let me think it over",
            ),
            (
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"city\": \"Par"}}"#,
                r#"{"city": "Par"#,
            ),
            // OpenAI chat: content, reasoning and tool arguments.
            (
                r#"{"id":"c1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"Sure, here it is"}}]}"#,
                "Sure, here it is",
            ),
            (
                r#"{"id":"c1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"reasoning_content":"First, the files"}}]}"#,
                "First, the files",
            ),
            (
                r#"{"id":"c1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"reasoning":"Then the tests"}}]}"#,
                "Then the tests",
            ),
            (
                r#"{"id":"c1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":\"src"}}]}}]}"#,
                r#"{"path":"src"#,
            ),
            // OpenAI Responses: any `*.delta` event's text.
            (
                r#"{"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"content_index":0,"delta":"Done in two steps"}"#,
                "Done in two steps",
            ),
            (
                r#"{"type":"response.function_call_arguments.delta","item_id":"fc_1","output_index":1,"delta":"{\"query\":\"rust"}"#,
                r#"{"query":"rust"#,
            ),
            // Gemini: text parts and function-call arguments as compact JSON.
            (
                r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"The answer is 42"}]}}]}"#,
                "The answer is 42",
            ),
            (
                r#"{"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"get_weather","args":{"city": "Paris"}}}]}}]}"#,
                r#"{"city":"Paris"}"#,
            ),
        ];
        for (json, text) in cases {
            assert!(count_text(text) > 0, "{text}");
            assert_eq!(
                AnswerText::default().push(&event(json)),
                count_text(text),
                "{json}"
            );
        }
        // `data:` without the space, and CRLF line ends.
        let crlf = "data:{\"choices\":[{\"delta\":{\"content\":\"over CRLF\"}}]}\r\n\r\n";
        assert_eq!(
            AnswerText::default().push(crlf.as_bytes()),
            count_text("over CRLF")
        );
        // Several events in one chunk are each counted.
        let two = [
            event(r#"{"choices":[{"delta":{"content":"one "}}]}"#),
            event(r#"{"choices":[{"delta":{"content":"two"}}]}"#),
        ]
        .concat();
        assert_eq!(
            AnswerText::default().push(&two),
            count_text("one ") + count_text("two")
        );
    }

    /// A whole answer, pushed in chunks of `size` bytes: what its text comes
    /// to once it has ended.
    fn whole(json: &str, size: usize) -> (u64, AnswerText) {
        let mut answer = AnswerText::default();
        for chunk in json.as_bytes().chunks(size) {
            assert_eq!(answer.push(chunk), 0, "counted when it ends");
        }
        (answer.end(), answer)
    }

    fn tokens_of(texts: &[&str]) -> u64 {
        texts.iter().map(|t| count_text(t)).sum()
    }

    /// What a stream of the same answer counts, and nothing else of it.
    #[test]
    fn each_format_yields_a_whole_answers_text() {
        let cases: [(&str, &[&str]); 5] = [
            (
                r#"{"id":"msg_1","type":"message","role":"assistant","model":"not counted","content":[
                    {"type":"thinking","thinking":"Let me think it over","signature":"bm90IGNvdW50ZWQ="},
                    {"type":"text","text":"Hello there","citations":[{"cited_text":"not counted"}]},
                    {"type":"tool_use","id":"toolu_1","name":"weather","input":{"city": "Paris"}},
                    {"type":"tool_use","id":"toolu_2","name":"today","input":{}},
                    {"type":"web_search_tool_result","content":[{"title":"not counted","text":"nor this"}]}],
                    "stop_reason":"tool_use"}"#,
                &["Let me think it over", "Hello there", r#"{"city":"Paris"}"#],
            ),
            (
                r#"{"id":"c1","object":"chat.completion","choices":[
                    {"index":0,"message":{"role":"assistant","content":"Sure, here it is","reasoning_content":"First, the files"},
                     "logprobs":{"content":[{"token":"not counted"}]},"finish_reason":"stop"},
                    {"index":1,"message":{"role":"assistant","content":null,"reasoning":"Then the tests","tool_calls":[
                        {"id":"call_1","type":"function","function":{"name":"read","arguments":"{\"path\":\"src\"}"}},
                        {"id":"call_2","type":"function","function":{"name":"read","arguments":"{\"path\":\"docs\"}"}}]}}]}"#,
                &[
                    "Sure, here it is",
                    "First, the files",
                    "Then the tests",
                    r#"{"path":"src"}"#,
                    r#"{"path":"docs"}"#,
                ],
            ),
            (
                r#"{"id":"resp_1","object":"response","status":"completed","instructions":"not counted","output":[
                    {"type":"reasoning","summary":[{"type":"summary_text","text":"In short"}],
                     "content":[{"type":"reasoning_text","text":"At length"}],"encrypted_content":"bm90IGNvdW50ZWQ="},
                    {"type":"message","role":"assistant","content":[
                        {"type":"output_text","text":"Done in two steps","annotations":[{"title":"not counted"}]},
                        {"type":"refusal","refusal":"Not that one"}]},
                    {"type":"function_call","call_id":"fc_1","name":"find","arguments":"{\"query\":\"rust\"}"},
                    {"type":"custom_tool_call","call_id":"ct_1","name":"patch","input":"*** Begin Patch"},
                    {"type":"code_interpreter_call","code":"print(42)","outputs":[{"type":"logs","logs":"not counted"}]},
                    {"type":"mcp_call","name":"ask","arguments":"{\"q\":1}","output":"not counted"},
                    {"type":"shell_call","action":{"commands":["ls -l","cat notes"],"timeout_ms":1000,"max_output_length":null}},
                    {"type":"apply_patch_call","operation":{"type":"update_file","path":"not counted","diff":"@@ -1 +1 @@"}},
                    {"type":"web_search_call","action":{"type":"search","query":"not counted"}}]}"#,
                &[
                    "In short",
                    "At length",
                    "Done in two steps",
                    "Not that one",
                    r#"{"query":"rust"}"#,
                    "*** Begin Patch",
                    "print(42)",
                    r#"{"q":1}"#,
                    "ls -l",
                    "cat notes",
                    "@@ -1 +1 @@",
                ],
            ),
            (
                r#"{"candidates":[{"content":{"role":"model","parts":[
                    {"text":"Thinking first","thought":true},
                    {"text":"The answer is 42"},
                    {"inlineData":{"mimeType":"image/png","data":"bm90IGNvdW50ZWQ="}},
                    {"functionCall":{"name":"get_weather","args":{"city": "Paris"}}}]},"finishReason":"STOP"}],
                    "modelVersion":"not counted"}"#,
                &["Thinking first", "The answer is 42", r#"{"city":"Paris"}"#],
            ),
            // An error in place of an answer, and answers without any text.
            (
                r#"{"error":{"message":"not counted","type":"server_error"},"message":{"content":"nor this"}}"#,
                &[],
            ),
        ];
        for (json, texts) in cases {
            let want = tokens_of(texts);
            assert_eq!(whole(json, json.len()).0, want, "{json}");
            // Split anywhere, a character in the middle too.
            for size in [1, 7, 100] {
                assert_eq!(whole(json, size).0, want, "{size} bytes at once: {json}");
            }
            // Blank before it, and again once it was counted.
            let (tokens, mut answer) = whole(&format!("\r\n {json}\n"), 3);
            assert_eq!((tokens, answer.end()), (want, 0), "{json}");
        }
    }

    /// Of an answer cut off on its way, what came of its text.
    #[test]
    fn a_whole_answer_cut_short_is_counted_as_far_as_it_came() {
        let json = r#"{"choices":[{"message":{"content":"first"}},{"message":{"content":"漢字 and\nmore"}}]}"#;
        for (until, text) in [
            (r#"{"choices":[{"mess"#, &[][..]),
            (r#"first"}},{"message""#, &["first"]),
            ("漢字 an", &["first", "漢字 an"]),
            ("漢字 and\\", &["first", "漢字 and"]),
        ] {
            let end = json.find(until).unwrap() + until.len();
            assert_eq!(whole(&json[..end], 9).0, tokens_of(text), "until {until}");
        }
        // In an escape.
        let escaped = r#"{"choices":[{"message":{"content":"so \\ \u0041\ud83d\ude00"}}]}"#;
        for (until, text) in [
            (r"so \", "so "),
            (r"so \\", r"so \"),
            (r"so \\ \u00", r"so \ "),
            (r"\u0041", r"so \ A"),
            (r"\u0041\ud83d", r"so \ A"),
            (r"\u0041\ud83d\ude", r"so \ A"),
            (r"\u0041\ud83d\ude00", "so \\ A\u{1f600}"),
        ] {
            let end = escaped.find(until).unwrap() + until.len();
            let tokens = whole(&escaped[..end], 9).0;
            assert_eq!(tokens, tokens_of(&[text]), "until {until}");
        }
        // In the middle of a character.
        let end = json.find('字').unwrap() + 1;
        let mut answer = AnswerText::default();
        answer.push(&json.as_bytes()[..end]);
        assert_eq!(answer.end(), tokens_of(&["first", "漢"]));
    }

    /// Only the start of a very large answer is kept, and its text counted.
    #[test]
    fn a_very_large_whole_answer_is_kept_in_part() {
        let bulk = "x ".repeat(4 * MAX_LINE);
        for (json, texts) in [
            (
                format!(
                    r#"{{"choices":[{{"message":{{"content":"hello"}},"logprobs":"{bulk}"}}]}}"#
                ),
                vec!["hello".to_owned()],
            ),
            {
                let start = r#"{"choices":[{"message":{"content":""#;
                let kept = bulk[..MAX_LINE - start.len()].to_owned();
                (format!(r#"{start}{bulk}"}}}}]}}"#), vec![kept])
            },
        ] {
            let mut answer = AnswerText::default();
            for chunk in json.as_bytes().chunks(16 * 1024) {
                answer.push(chunk);
                assert!(answer.line.len() <= MAX_LINE);
            }
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            assert_eq!(answer.end(), tokens_of(&texts));
            assert_eq!(answer.line.capacity(), 0, "let go");
        }
    }

    /// What isn't JSON from its first byte on is no whole answer.
    #[test]
    fn other_bodies_have_no_text_at_their_end() {
        for body in [
            &b"\x1f\x8b\x08\x00{\"choices\":[{\"message\":{\"content\":\"hi\"}}]}"[..],
            b"upstream error: {\"choices\":[{\"message\":{\"content\":\"hi\"}}]}",
            b"data: {\"choices\":[{\"message\":{\"content\":\"hi\"}}]}",
            b"",
            b" \n",
        ] {
            let mut answer = AnswerText::default();
            assert_eq!((answer.push(body), answer.end()), (0, 0));
        }
    }

    /// The provider's counts in a whole answer, each in its format's place.
    #[test]
    fn a_whole_answers_usage_is_read() {
        let usage = |input, cache_read, cache_write| ProviderUsage {
            prompt: Some(PromptTokens {
                input,
                cache_read,
                cache_write,
            }),
            output: Some(20),
            start_output: None,
            finished: true,
        };
        for (json, want) in [
            (
                r#"{"type":"message","content":[],"usage":{"input_tokens":30,"cache_read_input_tokens":900,"cache_creation_input_tokens":70,"output_tokens":20}}"#,
                usage(1_000, Some(900), Some(70)),
            ),
            (
                r#"{"choices":[{"message":{"content":"a"}}],"usage":{"prompt_tokens":1000,"completion_tokens":20,"prompt_tokens_details":{"cached_tokens":600}}}"#,
                usage(1_000, Some(600), None),
            ),
            (
                r#"{"object":"response","output":[],"usage":{"input_tokens":1000,"input_tokens_details":{"cached_tokens":600},"output_tokens":20}}"#,
                usage(1_000, Some(600), None),
            ),
            (
                r#"{"candidates":[{"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":1000,"candidatesTokenCount":5,"thoughtsTokenCount":15}}"#,
                usage(1_000, None, None),
            ),
        ] {
            assert_eq!(whole(json, 10).1.usage(), want, "{json}");
        }
        // None given, or only zeros, which are no counts.
        for json in [
            r#"{"choices":[{"message":{"content":"a"}}]}"#,
            r#"{"choices":[{"message":{"content":"a"}}],"usage":null}"#,
            r#"{"type":"message","content":[],"usage":{"input_tokens":0,"output_tokens":0}}"#,
        ] {
            let usage = whole(json, 10).1.usage();
            assert_eq!((usage.prompt, usage.output), (None, None), "{json}");
        }
    }

    #[test]
    fn split_events_are_counted_once() {
        let text = "split across two chunks of the stream";
        let whole = event(&format!(
            r#"{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":"{text}"}}}}"#
        ));
        for at in [1, 20, whole.len() / 2, whole.len() - 2, whole.len() - 1] {
            let mut answer = AnswerText::default();
            let first = answer.push(&whole[..at]);
            let second = answer.push(&whole[at..]);
            assert_eq!(first + second, count_text(text), "split at {at}");
        }
        // Split between the CR and the LF of a CRLF line end.
        let crlf =
            format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{text}\"}}}}]}}\r\n\r\n");
        let at = crlf.find('\r').unwrap() + 1;
        let mut answer = AnswerText::default();
        let total = answer.push(&crlf.as_bytes()[..at]) + answer.push(&crlf.as_bytes()[at..]);
        assert_eq!(total, count_text(text));
    }

    #[test]
    fn usage_and_bookkeeping_events_add_nothing() {
        let chunks = [
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"model\":\"claude-sonnet-5-5\",\"usage\":{\"input_tokens\":25,\"output_tokens\":1}}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: ping\ndata: {\"type\": \"ping\"}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":15}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
            "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15}}\n\n",
            "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":5}}}\n\n",
            "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":10}}\n\n",
            "data: [DONE]\n\n",
            ": keep-alive comment\n\n",
            "data: not json\n\n",
        ];
        for chunk in chunks {
            assert_eq!(AnswerText::default().push(chunk.as_bytes()), 0, "{chunk}");
        }
    }

    /// An answer isn't kept to be counted when its text decides nothing.
    #[test]
    fn text_is_wanted_until_the_charge_is_known() {
        let counted = |status, output| {
            let tallies = Tallies::new();
            let id = tallies.open();
            tallies.set_status(&id, status);
            tallies.counted(&id, PromptTokens::default(), output);
            tallies.wants_text(&id)
        };
        assert!(counted(200, None));
        assert!(counted(200, Some(0)), "no count, if there is text");
        assert!(!counted(200, Some(20)));
        assert!(!counted(429, None));

        let tallies = Tallies::new();
        let id = tallies.open();
        assert!(tallies.wants_text(&id));
        // So far: a stream's counts.
        let output = Some(5);
        let so_far = ProviderUsage {
            output,
            ..ProviderUsage::default()
        };
        tallies.set_usage(&id, so_far);
        assert!(tallies.wants_text(&id));
        tallies.reported(&id).unwrap();
        assert!(!tallies.wants_text(&id), "charged already");
    }

    #[tokio::test]
    async fn wait_returns_a_finished_tally_once() {
        let tallies = Tallies::new();
        let id = tallies.open();
        assert_eq!(id.len(), 32);
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert_ne!(tallies.open(), id, "every request gets its own ID");
        tallies.set_status(&id, 200);
        tallies.add(&id, 3);
        tallies.add(&id, 4);
        // Finished while the charge is already waiting.
        let waiting = {
            let tallies = tallies.clone();
            let id = id.clone();
            tokio::spawn(async move { tallies.wait(&id, Duration::from_secs(1)).await })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        tallies.finish(&id);
        assert_eq!(
            waiting.await.unwrap(),
            Some(Tally {
                status: Some(200),
                answer_o200k: 7,
                ..Tally::default()
            })
        );
        assert_eq!(tallies.wait(&id, Duration::from_millis(50)).await, None);
        assert_eq!(tallies.wait("unknown", Duration::from_secs(5)).await, None);

        // Finished before the charge asks.
        let early = tallies.open();
        tallies.finish(&early);
        assert_eq!(
            tallies.wait(&early, Duration::ZERO).await,
            Some(Tally {
                status: None,
                answer_o200k: 0,
                ..Tally::default()
            })
        );
        // A discarded tally is gone.
        let dropped = tallies.open();
        tallies.finish(&dropped);
        tallies.discard(&dropped);
        assert_eq!(tallies.wait(&dropped, Duration::ZERO).await, None);
    }

    #[tokio::test]
    async fn wait_times_out_without_finish() {
        let tallies = Tallies::new();
        let id = tallies.open();
        tallies.add(&id, 5);
        let started = Instant::now();
        assert_eq!(tallies.wait(&id, Duration::from_millis(50)).await, None);
        assert!(started.elapsed() >= Duration::from_millis(50));
    }

    #[tokio::test]
    async fn old_tallies_are_swept() {
        let start = Instant::now();
        let now = Arc::new(Mutex::new(start));
        let clock_now = Arc::clone(&now);
        let tallies = Tallies::with_clock(Arc::new(move || *clock_now.lock().unwrap()));
        let advance = |minutes: u64| *now.lock().unwrap() += Duration::from_secs(minutes * 60);

        let old = tallies.open();
        tallies.finish(&old);
        let busy = tallies.open(); // a long stream still relaying text
        advance(6);
        tallies.add(&busy, 1);
        advance(5); // 11 minutes since both opened
        let new = tallies.open();
        for id in [&busy, &new] {
            tallies.finish(id);
        }
        assert_eq!(tallies.wait(&old, Duration::ZERO).await, None, "swept");
        assert!(
            tallies.wait(&busy, Duration::ZERO).await.is_some(),
            "touched 5 minutes ago"
        );
        assert!(tallies.wait(&new, Duration::ZERO).await.is_some());
    }

    #[tokio::test]
    async fn start_records_once_and_replaces_the_usage() {
        let tallies = Tallies::new();
        assert_eq!(tallies.start("unknown", start(10)), Recorded::Unknown);
        let id = tallies.open();
        assert_eq!(tallies.start(&id, start(10)), Recorded::First);
        // A response-side call without the output count: its counts win.
        assert_eq!(tallies.start(&id, start(12)), Recorded::Again);
        tallies.finish(&id);
        let (recorded, _) = tallies
            .unreported(&id, Duration::ZERO, Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(recorded, start(12));
    }

    #[tokio::test]
    async fn an_unreported_stream_is_taken_after_its_end_and_the_grace() {
        let tallies = Tallies::new();
        let id = tallies.open();
        tallies.start(&id, start(10));
        tallies.set_status(&id, 200);
        tallies.add(&id, 7);
        let watcher = {
            let (tallies, id) = (tallies.clone(), id.clone());
            tokio::spawn(async move {
                tallies
                    .unreported(&id, Duration::from_millis(100), Duration::from_secs(5))
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!watcher.is_finished(), "waits for the stream's end");
        let ended = Instant::now();
        tallies.finish(&id);
        let (recorded, tally) = watcher.await.unwrap().expect("taken for an estimate");
        assert!(
            ended.elapsed() >= Duration::from_millis(100),
            "then the grace"
        );
        assert_eq!(recorded, start(10));
        assert_eq!(
            tally,
            Tally {
                status: Some(200),
                answer_o200k: 7,
                ..Tally::default()
            }
        );
        assert_eq!(tallies.wait(&id, Duration::ZERO).await, None, "taken");
        assert_eq!(
            tallies
                .unreported("unknown", Duration::ZERO, Duration::from_secs(5))
                .await,
            None
        );
    }

    #[tokio::test]
    async fn a_report_takes_the_tally_first() {
        let tallies = Tallies::new();
        // A report while the stream runs, and one in the grace after its end.
        for after_the_end in [false, true] {
            let id = tallies.open();
            tallies.start(&id, start(10));
            let watcher = {
                let (tallies, id) = (tallies.clone(), id.clone());
                tokio::spawn(async move {
                    tallies
                        .unreported(&id, Duration::from_millis(300), Duration::from_secs(5))
                        .await
                })
            };
            if after_the_end {
                tallies.finish(&id);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(
                tallies.reported(&id).is_some(),
                "after the end: {after_the_end}"
            );
            tallies.finish(&id); // the hook ends its stream later; nothing to finish
            assert_eq!(
                watcher.await.unwrap(),
                None,
                "after the end: {after_the_end}"
            );
        }
        // No tally here (another Sekisho's stream hook): the report is charged.
        assert_eq!(
            tallies.reported("unknown"),
            Some((None, Tally::default())),
            "charged all the same"
        );
    }

    #[tokio::test]
    async fn an_estimate_refuses_a_late_report() {
        let tallies = Tallies::new();
        let id = tallies.open();
        tallies.start(&id, start(10));
        tallies.finish(&id);
        assert!(
            tallies
                .unreported(&id, Duration::ZERO, Duration::from_secs(1))
                .await
                .is_some()
        );
        assert_eq!(tallies.reported(&id), None, "already estimated");
        assert_eq!(tallies.start(&id, start(10)), Recorded::Estimated);
    }

    #[tokio::test]
    async fn a_stream_that_never_ends_is_taken_after_the_longest_wait() {
        let tallies = Tallies::new();
        let id = tallies.open();
        tallies.start(&id, start(10));
        tallies.add(&id, 3);
        let started = Instant::now();
        let (_, tally) = tallies
            .unreported(&id, Duration::from_secs(5), Duration::from_millis(200))
            .await
            .expect("taken after the longest wait");
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(200), "{waited:?}");
        assert!(
            waited < Duration::from_secs(5),
            "no grace after it: {waited:?}"
        );
        assert_eq!(tally.answer_o200k, 3);
        assert_eq!(tallies.reported(&id), None);
    }

    /// A long stream keeps its tally while it relays text, so agentgateway's
    /// report, when the provider's usage arrives, is charged.
    #[tokio::test]
    async fn a_stream_that_keeps_sending_is_not_cut_short() {
        let tallies = Tallies::new();
        let id = tallies.open();
        tallies.start(&id, start(10));
        let watcher = {
            let (tallies, id) = (tallies.clone(), id.clone());
            tokio::spawn(async move {
                tallies
                    .unreported(&id, Duration::from_millis(300), Duration::from_millis(200))
                    .await
            })
        };
        for _ in 0..8 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            tallies.add(&id, 1); // 400 ms of text, twice the quiet limit
        }
        assert!(
            !watcher.is_finished(),
            "a stream that changes isn't stalled"
        );
        assert!(
            tallies.reported(&id).is_some(),
            "the provider's report is charged"
        );
        assert_eq!(watcher.await.unwrap(), None);
    }

    /// The sweep drops idle tallies nobody watches, but keeps a watched
    /// tally until its watcher takes it, and an estimated request's mark
    /// for [`KEEP`], so a late report is refused without asking the database.
    #[tokio::test]
    async fn the_sweep_keeps_watched_tallies_and_estimates() {
        let now = Arc::new(Mutex::new(Instant::now()));
        let clock_now = Arc::clone(&now);
        let tallies = Tallies::with_clock(Arc::new(move || *clock_now.lock().unwrap()));
        let advance = |minutes: u64| *now.lock().unwrap() += Duration::from_secs(minutes * 60);

        let idle = tallies.open();
        let watched = tallies.open();
        tallies.start(&watched, start(10));
        let estimated = tallies.open();
        tallies.start(&estimated, start(10));
        tallies.finish(&estimated);
        assert!(
            tallies
                .unreported(&estimated, Duration::ZERO, STALLED)
                .await
                .is_some()
        );

        advance(9);
        tallies.open(); // sweeps
        assert_eq!(
            tallies.reported(&estimated),
            None,
            "the estimate's mark is kept"
        );

        advance(2);
        tallies.open();
        assert_eq!(tallies.start(&idle, start(10)), Recorded::Unknown, "swept");
        assert_eq!(
            tallies.start(&watched, start(10)),
            Recorded::Again,
            "watched: kept"
        );
        assert!(
            tallies.reported(&estimated).is_some(),
            "the mark expires after KEEP"
        );
    }

    #[test]
    fn each_format_yields_the_providers_counts() {
        let usage = |input, cache_read, cache_write| PromptTokens {
            input,
            cache_read,
            cache_write,
        };
        let cases: [(&[&str], ProviderUsage); 9] = [
            // Anthropic: the prompt at the start (uncached input plus cache
            // reads and writes), the output count in the last delta.
            (
                &[
                    r#"{"type":"message_start","message":{"id":"m","role":"assistant","content":[],"usage":{"input_tokens":5000,"cache_read_input_tokens":95000,"cache_creation_input_tokens":200,"output_tokens":1}}}"#,
                ],
                ProviderUsage {
                    prompt: Some(usage(100_200, Some(95_000), Some(200))),
                    output: None,
                    start_output: Some(1),
                    finished: false,
                },
            ),
            (
                &[
                    r#"{"type":"message_start","message":{"usage":{"input_tokens":30,"output_tokens":1}}}"#,
                    r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":57}}"#,
                ],
                ProviderUsage {
                    prompt: Some(usage(30, None, None)),
                    output: Some(57),
                    start_output: Some(1),
                    finished: true,
                },
            ),
            // A translated stream's empty start counts nothing.
            (
                &[
                    r#"{"type":"message_start","message":{"usage":{"input_tokens":0,"output_tokens":0}}}"#,
                ],
                ProviderUsage::default(),
            ),
            // OpenAI chat: the usage chunk at the end.
            (
                &[
                    r#"{"id":"c","object":"chat.completion.chunk","choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":20,"total_tokens":1020,"prompt_tokens_details":{"cached_tokens":600}}}"#,
                ],
                ProviderUsage {
                    prompt: Some(usage(1000, Some(600), None)),
                    output: Some(20),
                    start_output: None,
                    finished: true,
                },
            ),
            // A host that sends the counts so far with every chunk.
            (
                &[
                    r#"{"choices":[{"delta":{"content":"a"},"finish_reason":null}],"usage":{"prompt_tokens":1000,"completion_tokens":1}}"#,
                ],
                ProviderUsage {
                    prompt: Some(usage(1000, None, None)),
                    output: Some(1),
                    start_output: None,
                    finished: false,
                },
            ),
            (
                &[
                    r#"{"choices":[{"delta":{"content":"a"}}],"usage":{"prompt_tokens":1000,"completion_tokens":1}}"#,
                    r#"{"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":1000,"completion_tokens":20}}"#,
                ],
                ProviderUsage {
                    prompt: Some(usage(1000, None, None)),
                    output: Some(20),
                    start_output: None,
                    finished: true,
                },
            ),
            // OpenAI Responses.
            (
                &[
                    r#"{"type":"response.completed","response":{"usage":{"input_tokens":900,"input_tokens_details":{"cached_tokens":100},"output_tokens":45}}}"#,
                ],
                ProviderUsage {
                    prompt: Some(usage(900, Some(100), None)),
                    output: Some(45),
                    start_output: None,
                    finished: true,
                },
            ),
            // Gemini: the counts so far in every chunk.
            (
                &[
                    r#"{"candidates":[{"content":{"parts":[{"text":"a"}]}}],"usageMetadata":{"promptTokenCount":700,"cachedContentTokenCount":300,"candidatesTokenCount":1}}"#,
                ],
                ProviderUsage {
                    prompt: Some(usage(700, Some(300), None)),
                    output: Some(1),
                    start_output: None,
                    finished: false,
                },
            ),
            (
                &[
                    r#"{"candidates":[{"content":{"parts":[{"text":"b"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":700,"candidatesTokenCount":12,"thoughtsTokenCount":30}}"#,
                ],
                ProviderUsage {
                    prompt: Some(usage(700, None, None)),
                    output: Some(42),
                    start_output: None,
                    finished: true,
                },
            ),
        ];
        for (events, want) in cases {
            let mut answer = AnswerText::default();
            for json in events {
                answer.push(&event(json));
            }
            assert_eq!(answer.usage(), want, "{events:?}");
        }
    }

    /// A host that reports no usage, to a client of another format:
    /// agentgateway fills the last event it has to write with zeros. No answer
    /// has a prompt of 0 tokens, so those are no counts, and the text counts.
    #[test]
    fn zeros_all_through_are_no_counts() {
        let ended = ProviderUsage {
            finished: true,
            ..ProviderUsage::default()
        };
        for events in [
            // To a Messages client, from Chat Completions and from Responses.
            &[
                r#"{"type":"message_start","message":{"usage":{"input_tokens":0,"output_tokens":0}}}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"input_tokens":0,"output_tokens":0}}"#,
            ][..],
            &[
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}"#,
            ],
            // The other formats, should a host or a translation do the same.
            &[
                r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
                r#"{"choices":[],"usage":{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0}}"#,
            ],
            &[
                r#"{"type":"response.completed","response":{"usage":{"input_tokens":0,"output_tokens":0}}}"#,
            ],
            &[r#"{"type":"response.completed","response":{"usage":null}}"#],
            &[
                r#"{"candidates":[{"content":{"parts":[]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":0,"candidatesTokenCount":0}}"#,
            ],
        ] {
            let mut answer = AnswerText::default();
            for json in events {
                answer.push(&event(json));
            }
            assert_eq!(answer.usage(), ended, "{events:?}");
        }
    }

    /// A last count of 0 after a larger one takes nothing back, and neither is
    /// then the answer's final count. After a prompt count alone, 0 is the
    /// provider's own; an event without an output count changes nothing.
    #[test]
    fn a_count_of_0_never_replaces_a_larger_one() {
        let cases: [(&[&str], Option<u64>, bool); 5] = [
            (
                &[
                    r#"{"choices":[{"delta":{"content":"a"}}],"usage":{"prompt_tokens":9,"completion_tokens":4}}"#,
                    r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
                    r#"{"choices":[],"usage":{"prompt_tokens":0,"completion_tokens":0}}"#,
                ],
                Some(4),
                false,
            ),
            (
                &[
                    r#"{"type":"message_start","message":{"usage":{"input_tokens":30,"output_tokens":1}}}"#,
                    r#"{"type":"message_delta","delta":{},"usage":{"output_tokens":4}}"#,
                    r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":0}}"#,
                ],
                Some(4),
                false,
            ),
            (
                &[
                    r#"{"candidates":[{"content":{"parts":[{"text":"a"}]}}],"usageMetadata":{"promptTokenCount":7,"candidatesTokenCount":4}}"#,
                    r#"{"candidates":[{"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":7}}"#,
                ],
                Some(4),
                false,
            ),
            (
                &[
                    r#"{"type":"message_start","message":{"usage":{"input_tokens":30,"output_tokens":1}}}"#,
                    r#"{"type":"message_delta","delta":{"stop_reason":"refusal"},"usage":{"output_tokens":0}}"#,
                ],
                Some(0),
                true,
            ),
            (
                &[
                    r#"{"choices":[{"delta":{"content":"a"}}],"usage":{"prompt_tokens":9,"completion_tokens":4}}"#,
                    r#"{"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":9}}"#,
                ],
                Some(4),
                true,
            ),
        ];
        for (events, output, finished) in cases {
            let mut answer = AnswerText::default();
            for json in events {
                answer.push(&event(json));
            }
            let usage = answer.usage();
            assert_eq!(
                (usage.output, usage.finished),
                (output, finished),
                "{events:?}"
            );
        }
    }

    /// A response-side call's counts (the provider's, from agentgateway)
    /// beat the request-side call's prompt count, whichever is handled last.
    #[tokio::test]
    async fn a_request_side_start_never_replaces_reported_counts() {
        let tallies = Tallies::new();
        let reported = Start {
            output: Some(1),
            prompt: PromptTokens {
                input: 1_000,
                cache_read: Some(600),
                cache_write: None,
            },
            from_response: true,
            ..start(0)
        };
        let id = tallies.open();
        assert_eq!(tallies.start(&id, reported.clone()), Recorded::First);
        assert_eq!(tallies.start(&id, start(8)), Recorded::Again);
        // Nor does what agentgateway had counted when the answer began.
        let counted = PromptTokens {
            input: 9,
            ..PromptTokens::default()
        };
        tallies.counted(&id, counted, None);
        tallies.finish(&id);
        // Nor does it wait for another report: there is only the one.
        let hour = Duration::from_secs(60 * 60);
        let taken = tallies.unreported(&id, hour, hour);
        let taken = tokio::time::timeout(Duration::from_secs(1), taken).await;
        let (recorded, _) = taken.expect("no wait").unwrap();
        assert_eq!(recorded, reported);
    }

    /// A report that comes while the wait for one runs ends it.
    #[tokio::test]
    async fn an_incomplete_report_ends_the_wait_for_one() {
        let tallies = Tallies::new();
        let id = tallies.open();
        tallies.start(&id, start(10));
        tallies.finish(&id);
        let hour = Duration::from_secs(60 * 60);
        let waiting = tokio::spawn({
            let (tallies, id) = (tallies.clone(), id.clone());
            async move { tallies.unreported(&id, hour, hour).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished(), "a report may come yet");
        let report = Start {
            output: Some(3),
            from_response: true,
            ..start(0)
        };
        tallies.start(&id, report);
        let taken = tokio::time::timeout(Duration::from_secs(1), waiting).await;
        let (recorded, _) = taken.expect("no wait").unwrap().unwrap();
        assert_eq!(
            (recorded.prompt.input, recorded.output),
            (10, Some(3)),
            "the prompt count there was, for a report without one"
        );
    }

    /// Everyone can tell from a request's ID which Sekisho relayed it.
    #[test]
    fn an_id_begins_with_its_replicas() {
        let tallies = Tallies::new();
        let (one, two) = (tallies.open(), tallies.open());
        assert_ne!(one, two);
        for id in [one, two] {
            assert_eq!(id.len(), 32);
            assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
            assert_eq!(&id[..REPLICA_DIGITS], tallies.replica());
        }
        assert_ne!(tallies.replica(), Tallies::new().replica());
    }

    /// agentgateway has a whole answer's counts when its headers come, and of
    /// a stream only its own count of the prompt.
    #[test]
    fn the_counts_at_the_answers_headers_are_kept() {
        let tallies = Tallies::new();
        let prompt = |input| PromptTokens {
            input,
            ..PromptTokens::default()
        };
        let stream = tallies.open();
        tallies.start(&stream, start(0));
        tallies.counted(&stream, prompt(12), None);
        tallies.counted(&stream, prompt(0), None); // knows nothing: changes nothing
        let (started, tally) = tallies.reported(&stream).unwrap();
        assert_eq!(started, Some(start(12)));
        assert_eq!(tally.usage, ProviderUsage::default());

        let whole = tallies.open();
        tallies.start(&whole, start(0));
        tallies.counted(&whole, prompt(12), Some(3));
        let (_, tally) = tallies.reported(&whole).unwrap();
        assert_eq!(
            tally.usage,
            ProviderUsage {
                prompt: Some(prompt(12)),
                output: Some(3),
                start_output: None,
                finished: true,
            }
        );
    }

    /// A report takes what the request started with and what the stream hook
    /// saw. The names are the first call's, whatever they are by the last,
    /// and a call that brings no prompt count leaves the one there is.
    #[test]
    fn a_report_takes_the_request_as_it_started() {
        let tallies = Tallies::new();
        let id = tallies.open();
        let later = |prompt| Start {
            context: context("renamed"),
            ..start(prompt)
        };
        tallies.start(&id, start(10));
        tallies.start(&id, later(12));
        tallies.start(&id, later(0));
        tallies.set_status(&id, 200);
        let (started, tally) = tallies.reported(&id).unwrap();
        assert_eq!(started, Some(start(12)));
        assert_eq!(tally.status, Some(200));
    }

    /// A finished tally that no rate-limit call claimed (count_tokens, or a
    /// path that isn't a model call) goes within two minutes, not ten.
    #[test]
    fn finished_tallies_nobody_watches_go_soon() {
        let now = Arc::new(Mutex::new(Instant::now()));
        let clock_now = Arc::clone(&now);
        let tallies = Tallies::with_clock(Arc::new(move || *clock_now.lock().unwrap()));
        let advance = |minutes: u64| *now.lock().unwrap() += Duration::from_secs(minutes * 60);

        let unclaimed = tallies.open();
        tallies.finish(&unclaimed);
        let running = tallies.open(); // still streaming, nobody watching yet
        let watched = tallies.open();
        tallies.start(&watched, start(10));
        tallies.finish(&watched);
        advance(2);
        tallies.open(); // sweeps
        assert_eq!(tallies.start(&unclaimed, start(10)), Recorded::Unknown);
        assert_eq!(tallies.start(&running, start(10)), Recorded::First);
        assert_eq!(tallies.start(&watched, start(10)), Recorded::Again);
    }

    /// agentgateway reports Anthropic's `message_start` output count as the
    /// output when a stream ends without `message_delta` (a provider error
    /// mid-answer). Such a report is stale until the stream shows its final
    /// count.
    #[test]
    fn a_report_of_the_start_count_is_stale() {
        let tallies = Tallies::new();
        let id = tallies.open();
        assert!(!tallies.stale(&id, 1), "no start count seen");
        let mut usage = ProviderUsage {
            start_output: Some(1),
            ..ProviderUsage::default()
        };
        tallies.set_usage(&id, usage);
        assert!(tallies.stale(&id, 1));
        assert!(!tallies.stale(&id, 20), "a count of its own");
        usage.output = Some(1); // `message_delta`: one token after all
        tallies.set_usage(&id, usage);
        assert!(!tallies.stale(&id, 1));
        assert!(!tallies.stale("unknown", 1));
    }
}
