//! The writer for the gateway path's audit records (D358, D359).
//!
//! The hooks decide a request in microseconds and must not wait for the
//! database, so `submit` only puts a record on a bounded queue and returns.
//! One task takes them off in batches and writes each batch with one
//! multi-row insert.
//!
//! **Nothing is dropped silently.** When the database doesn't answer, a batch
//! is tried again with backoff for up to 30 s; then it is dropped and counted.
//! When the queue is full (the writer is stuck on such a batch), the record
//! that doesn't fit is dropped and counted. [`AuditWriter::lost`] is the
//! count, and once the database answers again an `audit.records_lost` record
//! with the number lost since the last one is written (the alert on it is
//! Task 15's). A record that can never be inserted, such as one for a month
//! with no partition, is dropped alone and counted, not with its batch.
//!
//! **Refusals collapse (D359).** The first refusal of a kind (event, reason,
//! actor, credential, client address, route, environment, and for an
//! `account.*` one the person or client it is about) is held and the identical
//! ones that follow within 60 s are counted into it; the group is written as one row
//! with `count`, `first_seen` and `last_seen` when the minute ends, or at
//! once on [`AuditWriter::flush`]. For this, an IPv6 address counts as its
//! /64 and an IPv4-mapped one as its IPv4 address; the row keeps the first
//! refusal's full address. The groups are per replica and in memory:
//! what a crash loses is at most a minute of already-counted repeats of
//! refusals a replica had already begun to hold, and a stop flushes them.
//!
//! A recorded read of the audit (`audit.viewed`) collapses too, the one success
//! that does: the pages of one read, by what was asked for (its `details`),
//! are one row (D361).
//!
//! No request ever fails for audit in release 1 (D358).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sekisho_core::audit::{Actor, AuditEvent, ID_MAX, Outcome, cut};
use sekisho_core::client_address::one_client;
use time::OffsetDateTime;
use tokio::sync::mpsc::error::{TryRecvError, TrySendError};
use tokio::sync::{mpsc, oneshot};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::Instant;
use uuid::Uuid;

use super::calls::insert_calls;
use super::{Row, ToolCall, insert_rows};
use crate::{Store, StoreError};

/// How many records the queue holds, which is what `serve` asks for.
pub const QUEUE_CAPACITY: usize = 10_000;

/// How the writer batches, retries and collapses. The defaults are the
/// design's (D358, D359); only tests change them.
#[derive(Clone, Debug)]
pub struct WriterOptions {
    /// The most rows in one insert.
    pub batch: usize,
    /// How long a batch is tried again before it is dropped and counted.
    pub retry_for: Duration,
    /// How long one try may take, the wait for a connection included: a
    /// database that is stopped, or paused, answers nothing.
    pub attempt_timeout: Duration,
    /// How long identical refusals are folded into one row.
    pub collapse_window: Duration,
    /// How many groups are held at most; past it a refusal is written alone.
    pub max_groups: usize,
    /// How often the loss is reported again, when reporting it failed.
    pub report_every: Duration,
}

impl Default for WriterOptions {
    fn default() -> Self {
        Self {
            batch: 500,
            retry_for: Duration::from_secs(30),
            attempt_timeout: Duration::from_secs(10),
            collapse_window: Duration::from_secs(60),
            max_groups: 10_000,
            report_every: Duration::from_secs(5),
        }
    }
}

/// How often the warning that collapsing is saturated is written.
const SATURATED_WARNING_EVERY: Duration = Duration::from_secs(60);

/// The first wait between tries, doubled up to [`BACKOFF_MAX`].
const BACKOFF_START: Duration = Duration::from_millis(100);
const BACKOFF_MAX: Duration = Duration::from_secs(5);

enum Message {
    Event(Box<AuditEvent>),
    /// Under an ID its sender chose.
    EventAs(Uuid, Box<AuditEvent>),
    Call(Box<ToolCall>),
    /// Write everything held, then answer.
    Flush(oneshot::Sender<()>),
}

#[derive(Default)]
struct Counters {
    /// Records that found the queue full.
    queue_full: AtomicU64,
    /// Records of batches that couldn't be written, and those submitted after
    /// the writer's task ended.
    write_failed: AtomicU64,
    /// What the task holds that isn't written yet: groups and ready rows.
    held: AtomicU64,
}

/// Ends the writer's task when the watcher task that holds this is dropped,
/// which happens when the handle given out is aborted or the watcher ends: a
/// plain `JoinHandle` inside the watcher would only detach the task.
struct AbortOnDrop(AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A handle on the writer. Cheap to clone; the task ends, after writing what
/// it holds, when the last clone is dropped.
#[derive(Clone)]
pub struct AuditWriter {
    tx: mpsc::Sender<Message>,
    counters: Arc<Counters>,
}

impl AuditWriter {
    /// Starts the writer with a queue of `capacity` records
    /// ([`QUEUE_CAPACITY`] in the server).
    pub fn start(store: Store, capacity: usize) -> (Self, JoinHandle<()>) {
        Self::start_with(store, capacity, WriterOptions::default())
    }

    pub fn start_with(
        store: Store,
        capacity: usize,
        options: WriterOptions,
    ) -> (Self, JoinHandle<()>) {
        let (tx, rx) = mpsc::channel(capacity.max(1));
        let counters = Arc::new(Counters::default());
        let inner = tokio::spawn(
            Task {
                store,
                options,
                counters: Arc::clone(&counters),
                groups: HashMap::new(),
                ready: Vec::new(),
                acks: Vec::new(),
                reported: (0, 0),
                report_due: None,
                saturated_logged: None,
                report: None,
            }
            .run(rx),
        );
        // Watched, so that a panic is logged where someone looks and later
        // records are counted as lost, not as a full queue.
        let abort = AbortOnDrop(inner.abort_handle());
        let task = tokio::spawn(async move {
            let _abort = abort;
            if let Err(error) = inner.await
                && error.is_panic()
            {
                tracing::error!(
                    "the audit writer panicked: records are no longer written, and \
                     are counted as lost"
                );
            }
        });
        (Self { tx, counters }, task)
    }

    /// Queues `event`. Never waits: with the queue full, the record is
    /// dropped and counted in [`lost`](Self::lost).
    pub fn submit(&self, event: AuditEvent) {
        self.send(Message::Event(Box::new(event)));
    }

    /// [`submit`](Self::submit)s `event` under `id`, which a transaction
    /// that failed already tried to record it under: if that was saved after
    /// all and only its answer was lost, this adds no second row. Never
    /// merged with another.
    pub fn submit_as(&self, id: Uuid, event: AuditEvent) {
        self.send(Message::EventAs(id, Box::new(event)));
    }

    /// Queues the record of an MCP tool call or an agent call (D365), as
    /// [`submit`](Self::submit) does an event: it never waits, and one that
    /// doesn't fit is counted.
    pub fn call(&self, call: ToolCall) {
        self.send(Message::Call(Box::new(call)));
    }

    fn send(&self, message: Message) {
        match self.tx.try_send(message) {
            Ok(()) => {}
            Err(TrySendError::Closed(_)) => {
                // The task is gone: nothing will ever write this.
                let before = self.counters.write_failed.fetch_add(1, Ordering::Relaxed);
                if before.is_multiple_of(1000) {
                    tracing::error!(
                        dropped = before + 1,
                        "the audit writer has stopped; records are being dropped and counted"
                    );
                }
            }
            Err(TrySendError::Full(_)) => {
                let before = self.counters.queue_full.fetch_add(1, Ordering::Relaxed);
                // The first, and then every thousandth, so a stuck database
                // doesn't write a line per record on top of it.
                if before.is_multiple_of(1000) {
                    tracing::warn!(
                        dropped = before + 1,
                        "the audit queue is full; records are being dropped and counted"
                    );
                }
            }
        }
    }

    /// [`submit`](Self::submit)s a refusal (D354), with its line in the log:
    /// at `info`, target `audit`, the event, the reason and the request ID
    /// where there is one, and nothing else of the request.
    pub fn refused(&self, event: AuditEvent) {
        tracing::info!(
            target: "audit",
            action = event.name,
            reason = event.reason,
            request_id = event.request_id.as_deref(),
            "a request was refused"
        );
        self.submit(event);
    }

    /// How many records were dropped, since this writer started: the queue
    /// was full, or the database stayed away past the retries.
    pub fn lost(&self) -> u64 {
        self.counters.queue_full.load(Ordering::Relaxed)
            + self.counters.write_failed.load(Ordering::Relaxed)
    }

    /// How many records are queued or held and not yet written: what a stop
    /// that doesn't wait would discard.
    pub fn pending(&self) -> u64 {
        let queued = self.tx.max_capacity() - self.tx.capacity();
        queued as u64 + self.counters.held.load(Ordering::Relaxed)
    }

    /// Writes everything queued before this call, and every group of
    /// collapsed refusals, then reports any loss. Waits, for as long as the
    /// retries last, when the database is away: callers that mustn't wait
    /// (a stop) bound it with a timeout.
    pub async fn flush(&self) {
        let (ack, done) = oneshot::channel();
        if self.tx.send(Message::Flush(ack)).await.is_ok() {
            let _ = done.await;
        }
    }
}

/// What the writer holds for one row.
struct Held {
    /// Chosen when the event is taken, and kept through every try: a try that
    /// timed out but committed is not written twice.
    id: Uuid,
    event: AuditEvent,
    count: i32,
    first_seen: OffsetDateTime,
    last_seen: OffsetDateTime,
}

impl Held {
    fn single(event: AuditEvent) -> Self {
        Self::single_as(Uuid::now_v7(), event)
    }

    fn single_as(id: Uuid, event: AuditEvent) -> Self {
        Self {
            id,
            count: 1,
            first_seen: event.occurred_at,
            last_seen: event.occurred_at,
            event,
        }
    }

    fn row(&self) -> Row<'_> {
        Row {
            id: self.id,
            event: &self.event,
            count: self.count,
            first_seen: self.first_seen,
            last_seen: self.last_seen,
        }
    }
}

/// A row to write now.
enum Ready {
    Event(Box<Held>),
    /// Under an ID chosen when it was taken, as [`Held`]'s is.
    Call(Uuid, Box<ToolCall>),
}

impl Ready {
    fn event(event: AuditEvent) -> Self {
        Self::Event(Box::new(Held::single(event)))
    }
}

/// What makes two refusals one, or two reads of the audit (D359).
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    name: &'static str,
    reason: Option<&'static str>,
    credential: Option<String>,
    address: Option<IpAddr>,
    route: Option<&'static str>,
    /// Without it, what was tried in a second environment would be counted
    /// in the first one's record, and a search for the second finds nothing.
    environment: Option<Uuid>,
    /// Who the record names. Some refusals name a person and show no
    /// credential: without this, one person's record would count another's.
    actor: (&'static str, Option<Uuid>),
    /// Whose account, or which client, an `account.*` refusal is about
    /// (D376): often all that parts two of them.
    target: Option<String>,
    /// What an `audit.viewed` read, as text: two filters are two rows.
    details: Option<String>,
}

impl Key {
    fn of(event: &AuditEvent) -> Self {
        Self {
            name: event.name,
            reason: event.reason,
            credential: event
                .credential
                .as_ref()
                .map(|c| cut(&c.id, ID_MAX).to_owned()),
            address: event.client_address.map(one_client),
            route: event.route,
            environment: event.environment.as_ref().map(|env| env.id),
            actor: (event.actor.kind.as_str(), event.actor.id),
            target: event
                .target
                .as_ref()
                .filter(|_| event.name.starts_with("account."))
                .and_then(|target| target.id.clone()),
            details: (event.name == "audit.viewed").then(|| event.details.to_string()),
        }
    }
}

struct Group {
    held: Held,
    /// When it is written, whatever else comes.
    deadline: Instant,
}

/// What a round of writing came to.
#[derive(PartialEq, Eq)]
enum Wrote {
    /// There was nothing to write.
    Nothing,
    All,
    /// A batch was given up.
    GaveUp,
}

enum Failure {
    /// The database is away, slow or busy: try again.
    Transient(String),
    /// This data can't be inserted, however often it is tried.
    Permanent(String),
}

struct Task {
    store: Store,
    options: WriterOptions,
    counters: Arc<Counters>,
    groups: HashMap<Key, Group>,
    /// Rows to write now.
    ready: Vec<Ready>,
    /// Flushes to answer once everything is written.
    acks: Vec<oneshot::Sender<()>>,
    /// What `audit.records_lost` has reported so far (queue full, write
    /// failed).
    reported: (u64, u64),
    /// When a failed report is tried again.
    report_due: Option<Instant>,
    /// When the warning that collapsing is saturated was last written.
    saturated_logged: Option<Instant>,
    /// The report being tried, with the counts it covers. Kept, unchanged,
    /// until the database confirms it (see `report_lost`).
    report: Option<((u64, u64), Ready)>,
}

impl Task {
    async fn run(mut self, mut rx: mpsc::Receiver<Message>) {
        loop {
            let mut closed = false;
            let wake = self.next_wake();
            tokio::select! {
                message = rx.recv() => match message {
                    Some(message) => {
                        self.take(message);
                        // Whatever else is already queued, up to a batch.
                        while self.ready.len() < self.options.batch && self.acks.is_empty() {
                            match rx.try_recv() {
                                Ok(message) => self.take(message),
                                Err(TryRecvError::Empty) => break,
                                Err(TryRecvError::Disconnected) => {
                                    closed = true;
                                    break;
                                }
                            }
                        }
                    }
                    None => closed = true,
                },
                () = sleep_until(wake), if wake.is_some() => {}
            }
            let everything = closed || !self.acks.is_empty();
            if everything {
                self.release_all();
            } else {
                self.release_due(Instant::now());
            }
            self.counters.held.store(
                (self.groups.len() + self.ready.len()) as u64,
                Ordering::Relaxed,
            );
            let wrote = self.write_ready().await;
            self.counters
                .held
                .store(self.groups.len() as u64, Ordering::Relaxed);
            if wrote == Wrote::GaveUp && self.report_due.is_none() {
                // Even if nothing more is submitted, the loss is reported once
                // the database answers again.
                self.report_due = Some(Instant::now() + self.options.report_every);
            }
            let report_due = self.report_due.is_some_and(|at| at <= Instant::now());
            if everything || report_due || (wrote == Wrote::All && self.unreported()) {
                // A flush or a stop waits for the report; the rest tries once.
                self.report_lost(everything).await;
            }
            for ack in self.acks.drain(..) {
                let _ = ack.send(());
            }
            if closed {
                break;
            }
        }
    }

    fn take(&mut self, message: Message) {
        match message {
            Message::Flush(ack) => self.acks.push(ack),
            Message::Event(event) => self.add(*event),
            Message::EventAs(id, event) => {
                let held = Held::single_as(id, *event);
                self.ready.push(Ready::Event(Box::new(held)));
            }
            Message::Call(call) => self.ready.push(Ready::Call(Uuid::now_v7(), call)),
        }
    }

    /// Holds a refusal in its group, or readies any other record.
    fn add(&mut self, event: AuditEvent) {
        if !event.collapses() {
            self.ready.push(Ready::event(event));
            return;
        }
        let key = Key::of(&event);
        if let Some(group) = self.groups.get_mut(&key) {
            let held = &mut group.held;
            held.count = held.count.saturating_add(1);
            held.first_seen = held.first_seen.min(event.occurred_at);
            held.last_seen = held.last_seen.max(event.occurred_at);
        } else if self.groups.len() >= self.options.max_groups {
            let now = Instant::now();
            if self
                .saturated_logged
                .is_none_or(|at| now.duration_since(at) >= SATURATED_WARNING_EVERY)
            {
                self.saturated_logged = Some(now);
                tracing::warn!(
                    groups = self.groups.len(),
                    "audit collapsing is saturated: refusals of kinds not yet held are \
                     written one row each"
                );
            }
            self.ready.push(Ready::event(event));
        } else {
            let deadline = Instant::now() + self.options.collapse_window;
            self.groups.insert(
                key,
                Group {
                    held: Held::single(event),
                    deadline,
                },
            );
        }
    }

    /// Every group whose minute is over is ready to be written.
    fn release_due(&mut self, now: Instant) {
        let due: Vec<Key> = self
            .groups
            .iter()
            .filter(|(_, group)| group.deadline <= now)
            .map(|(key, _)| key.clone())
            .collect();
        for key in due {
            if let Some(group) = self.groups.remove(&key) {
                self.ready.push(Ready::Event(Box::new(group.held)));
            }
        }
    }

    fn release_all(&mut self) {
        let mut held: Vec<Held> = self.groups.drain().map(|(_, group)| group.held).collect();
        held.sort_by_key(|held| held.first_seen);
        self.ready
            .extend(held.into_iter().map(|held| Ready::Event(Box::new(held))));
    }

    /// When the loop must wake without a message: a group's end, or the next
    /// try at reporting a loss.
    fn next_wake(&self) -> Option<Instant> {
        self.groups
            .values()
            .map(|group| group.deadline)
            .chain(self.report_due)
            .min()
    }

    fn unreported(&self) -> bool {
        self.counters.queue_full.load(Ordering::Relaxed) > self.reported.0
            || self.counters.write_failed.load(Ordering::Relaxed) > self.reported.1
    }

    /// Writes the ready rows in batches, and whether the database took them.
    async fn write_ready(&mut self) -> Wrote {
        let rows = std::mem::take(&mut self.ready);
        if rows.is_empty() {
            return Wrote::Nothing;
        }
        let mut healthy = true;
        for chunk in rows.chunks(self.options.batch.max(1)) {
            if !healthy {
                // The database was away for a whole retry window: the rest of
                // the round doesn't wait for its own.
                self.lose(chunk.len(), "the database is away");
                continue;
            }
            match self.write_chunk(chunk).await {
                Ok(()) => {}
                Err(Failure::Transient(error)) => {
                    healthy = false;
                    self.lose(chunk.len(), &error);
                }
                Err(Failure::Permanent(error)) => {
                    // One bad row must not take its batch with it: each alone.
                    tracing::warn!(
                        error,
                        "an audit batch can't be inserted; writing each alone"
                    );
                    for row in chunk {
                        if !healthy {
                            self.lose(1, "the database is away");
                            continue;
                        }
                        match self.write_chunk(std::slice::from_ref(row)).await {
                            Ok(()) => {}
                            Err(Failure::Transient(error)) => {
                                healthy = false;
                                self.lose(1, &error);
                            }
                            Err(Failure::Permanent(error)) => self.lose(1, &error),
                        }
                    }
                }
            }
        }
        if healthy { Wrote::All } else { Wrote::GaveUp }
    }

    /// One batch, tried again with backoff while the failures are transient.
    async fn write_chunk(&self, chunk: &[Ready]) -> Result<(), Failure> {
        let started = Instant::now();
        let mut wait = BACKOFF_START;
        loop {
            match self.attempt(chunk).await {
                Ok(()) => return Ok(()),
                Err(failure @ Failure::Permanent(_)) => return Err(failure),
                Err(Failure::Transient(error)) => {
                    let left = self.options.retry_for.saturating_sub(started.elapsed());
                    if left.is_zero() {
                        return Err(Failure::Transient(error));
                    }
                    tokio::time::sleep(wait.min(left)).await;
                    wait = (wait * 2).min(BACKOFF_MAX);
                }
            }
        }
    }

    /// One try, bounded in time.
    async fn attempt(&self, chunk: &[Ready]) -> Result<(), Failure> {
        let work = async {
            let mut conn = self.store.pool.acquire().await?;
            let mut rows: Vec<Row<'_>> = Vec::new();
            let mut calls: Vec<(Uuid, &ToolCall)> = Vec::new();
            for ready in chunk {
                match ready {
                    Ready::Event(held) => rows.push(held.row()),
                    Ready::Call(id, call) => calls.push((*id, call)),
                }
            }
            // Two statements: when the second fails, the next try skips what
            // the first wrote, by its IDs.
            insert_rows(&mut conn, &rows).await?;
            insert_calls(&mut conn, &calls).await?;
            Ok::<(), StoreError>(())
        };
        match tokio::time::timeout(self.options.attempt_timeout, work).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(classify(error)),
            Err(_) => Err(Failure::Transient("timed out".to_owned())),
        }
    }

    fn lose(&self, rows: usize, error: &str) {
        self.counters
            .write_failed
            .fetch_add(rows as u64, Ordering::Relaxed);
        tracing::error!(
            rows,
            error,
            "audit records were lost: the database didn't take them"
        );
    }

    /// Writes `audit.records_lost` for what was lost since the last one, once
    /// the database takes it. With `patient` it is tried again for as long as
    /// a batch is; otherwise once. When it fails, the next try is
    /// `report_every` later.
    async fn report_lost(&mut self, patient: bool) {
        // A report still pending is tried again as it was, with the same ID,
        // time and counts, until the database confirms it: a try that timed
        // out may have been committed, and a new row for the same losses
        // would count them twice. Only then is what was lost since reported.
        if self.report.is_none() {
            let queue_full = self.counters.queue_full.load(Ordering::Relaxed);
            let write_failed = self.counters.write_failed.load(Ordering::Relaxed);
            let (full, failed) = (
                queue_full.saturating_sub(self.reported.0),
                write_failed.saturating_sub(self.reported.1),
            );
            if full + failed == 0 {
                self.report_due = None;
                return;
            }
            let event = AuditEvent::new(
                "audit.records_lost",
                Outcome::Failure,
                Actor::system(),
                OffsetDateTime::now_utc(),
            )
            .with_details(serde_json::json!({
                "lost": full + failed,
                "queue_full": full,
                "write_failed": failed,
            }));
            self.report = Some(((queue_full, write_failed), Ready::event(event)));
        }
        let Some((counts, held)) = self.report.take() else {
            return;
        };
        let one = std::slice::from_ref(&held);
        let written = if patient {
            self.write_chunk(one).await
        } else {
            self.attempt(one).await
        };
        match written {
            Ok(()) => {
                self.reported = counts;
                // What was lost while it was pending is the next report.
                self.report_due = self.unreported().then(Instant::now);
            }
            Err(Failure::Transient(error) | Failure::Permanent(error)) => {
                tracing::warn!(error, "couldn't record the lost audit records yet");
                self.report = Some((counts, held));
                self.report_due = Some(Instant::now() + self.options.report_every);
            }
        }
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Whether trying again could help. SQLSTATE classes 22 (data), 23
/// (integrity, which a missing partition is) and 42 (a missing table or
/// column) are the data's or the schema's, not the database's absence.
fn classify(error: StoreError) -> Failure {
    match error {
        StoreError::Db(sqlx::Error::Database(db)) => {
            let permanent = db
                .code()
                .is_some_and(|code| ["22", "23", "42"].iter().any(|c| code.starts_with(c)));
            // The message only: a check violation's detail holds the row.
            let message = db.message().to_owned();
            if permanent {
                Failure::Permanent(message)
            } else {
                Failure::Transient(message)
            }
        }
        StoreError::Db(sqlx::Error::Encode(error)) => Failure::Permanent(error.to_string()),
        other => Failure::Transient(other.to_string()),
    }
}
