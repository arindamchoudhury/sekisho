//! An export of the audit: every record of a window, as NDJSON or CSV.
//!
//! A task reads the records page by page and hands the bytes to the answer's
//! body through a channel of one, so it goes no faster than the client reads,
//! and it holds no connection of the database's while it waits.
//!
//! **A cut export never looks whole.** The body ends well only at the word of
//! the task ([`Part::End`]); a channel that closes without it is an error, and
//! the client's connection is cut.
//!
//! **Each export leaves one `audit.exported`**, written when the task ends,
//! however it ends: with the SHA-256 of what the connection took, and whether
//! that was all.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use sekisho_core::audit::{AuditContext, Outcome};
use sekisho_store::audit::query::{AuditPosition, AuditQuery, AuditRecord, Cell};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio_stream::Stream;
use uuid::Uuid;

use super::audit::{fields_of, hex, object, value};
use crate::app::{AppState, RunningExport};
use crate::auth::{AuditCaller, still_stands};

/// How many records are read at a time.
const PAGE: usize = 1000;
/// About how much is handed over at a time. Small, so that a slow client
/// still takes one in the time it has.
const CHUNK: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Ndjson,
    Csv,
}

impl Format {
    pub(super) fn parse(name: &str) -> Option<Self> {
        [Self::Ndjson, Self::Csv]
            .into_iter()
            .find(|format| format.as_str() == name)
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Ndjson => "ndjson",
            Self::Csv => "csv",
        }
    }

    pub(super) fn media_type(self) -> &'static str {
        match self {
            Self::Ndjson => "application/x-ndjson",
            Self::Csv => "text/csv",
        }
    }
}

/// An export that may begin.
pub(super) struct Export {
    pub state: AppState,
    pub caller: AuditCaller,
    pub ctx: AuditContext,
    pub query: AuditQuery,
    pub format: Format,
    pub from: OffsetDateTime,
    pub to: OffsetDateTime,
    /// The file's, after `sekisho-audit-`.
    pub name: &'static str,
    /// What was asked for, for the record.
    pub details: Value,
}

impl Export {
    /// The answer, whose body a task of its own fills.
    pub(super) fn answer(self) -> Response {
        let (chunks, parts) = mpsc::channel(1);
        let format = self.format.as_str();
        let content_type = match self.format {
            Format::Ndjson => Format::Ndjson.media_type(),
            Format::Csv => "text/csv; charset=utf-8; header=present",
        };
        let file = format!(
            "attachment; filename=\"sekisho-audit-{}.{format}\"",
            self.name
        );
        let sending = Sending {
            _running: self.state.export_begins(),
            stall: self.state.export_stall(),
            chunks,
            waiting: None,
            hash: Sha256::new(),
            rows: 0,
            bytes: 0,
            // What a task that is dropped or panics leaves.
            ended: Some(Ended::Error),
            export: self,
        };
        tokio::spawn(sending.run());
        let headers = [
            (CONTENT_TYPE, content_type.to_owned()),
            (CONTENT_DISPOSITION, file),
        ];
        (headers, Body::from_stream(Parts(Some(parts)))).into_response()
    }
}

/// Why an export ended before its last record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    ClientGone,
    /// The client took nothing for too long.
    Stalled,
    /// Sekisho stops.
    Stopped,
    /// The session ended, the person was disabled, or is neither an admin nor
    /// an auditor any more; or the audit key was revoked or expired.
    NotAllowed,
    Error,
}

impl Ended {
    fn as_str(self) -> &'static str {
        match self {
            Self::ClientGone => "client_gone",
            Self::Stalled => "stalled",
            Self::Stopped => "stopped",
            Self::NotAllowed => "not_allowed",
            Self::Error => "error",
        }
    }
}

enum Part {
    Chunk(Bytes),
    /// All of it was sent.
    End,
}

/// The body: what the task sends, and an error if it goes without a word.
struct Parts(Option<mpsc::Receiver<Part>>);

impl Stream for Parts {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(parts) = &mut self.0 else {
            return Poll::Ready(None);
        };
        let part = std::task::ready!(parts.poll_recv(cx));
        if let Some(Part::Chunk(chunk)) = part {
            return Poll::Ready(Some(Ok(chunk)));
        }
        self.0 = None;
        Poll::Ready(match part {
            Some(_) => None,
            None => Some(Err(io::Error::other("the export was cut short"))),
        })
    }
}

/// The task's side. Its record is written when it is dropped.
struct Sending {
    export: Export,
    chunks: mpsc::Sender<Part>,
    /// The last chunk sent, until the connection takes it, and its records.
    waiting: Option<(Bytes, u64)>,
    hash: Sha256,
    rows: u64,
    bytes: u64,
    ended: Option<Ended>,
    stall: Duration,
    /// Last, so that a stop waits until the record is with the writer.
    _running: RunningExport,
}

impl Sending {
    async fn run(mut self) {
        let stopped = self.export.state.stopped();
        let chunks = self.chunks.clone();
        self.ended = tokio::select! {
            biased;
            sent = self.send_all() => sent.err(),
            () = stopped => Some(Ended::Stopped),
            () = chunks.closed() => Some(Ended::ClientGone),
        };
    }

    async fn send_all(&mut self) -> Result<(), Ended> {
        let fields = fields_of(self.export.query.source);
        let mut buffer = String::new();
        if self.export.format == Format::Csv {
            let names = fields.iter().map(|(_, field)| (*field).to_owned());
            write_row(&mut buffer, names);
        }
        let mut rows = 0;
        let mut after = AuditPosition {
            at: self.export.from,
            id: Uuid::nil(),
        };
        loop {
            let store = self.export.state.store();
            let page = store
                .export_audit(&self.export.query, after, self.export.to, PAGE)
                .await
                .map_err(failed)?;
            let more = page.len() == PAGE;
            if let Some(last) = page.last() {
                after = AuditPosition {
                    at: last.recorded_at,
                    id: last.id,
                };
            }
            for record in page {
                match self.export.format {
                    Format::Ndjson => {
                        buffer.push_str(&Value::Object(object(&fields, &record)).to_string());
                        buffer.push('\n');
                    }
                    Format::Csv => {
                        let cells = fields.iter().map(|(column, _)| cell(&record, column));
                        write_row(&mut buffer, cells);
                    }
                }
                rows += 1;
                if buffer.len() >= CHUNK {
                    self.send(&mut buffer, &mut rows).await?;
                }
            }
            if !buffer.is_empty() {
                self.send(&mut buffer, &mut rows).await?;
            }
            if !more {
                break;
            }
            // Who asked may have lost the right to it meanwhile.
            if !still_stands(&self.export.state, &self.export.caller)
                .await
                .map_err(failed)?
            {
                return Err(Ended::NotAllowed);
            }
        }
        // The connection has it all; only now is it whole.
        self.room().await?.send(Part::End);
        Ok(())
    }

    /// Hands over what is in the buffer.
    async fn send(&mut self, buffer: &mut String, rows: &mut u64) -> Result<(), Ended> {
        let chunk = Bytes::from(std::mem::take(buffer));
        let part = Part::Chunk(chunk.clone());
        self.room().await?.send(part);
        self.waiting = Some((chunk, std::mem::take(rows)));
        Ok(())
    }

    /// Waits until the connection has taken the chunk before.
    async fn room(&mut self) -> Result<mpsc::Permit<'_, Part>, Ended> {
        let room = tokio::time::timeout(self.stall, self.chunks.reserve())
            .await
            .map_err(|_| Ended::Stalled)?
            .map_err(|_| Ended::ClientGone)?;
        if let Some((chunk, rows)) = self.waiting.take() {
            self.hash.update(&chunk);
            self.bytes += chunk.len() as u64;
            self.rows += rows;
        }
        Ok(room)
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        // The last chunk of a cut export: the connection may have it, so it
        // counts.
        if let Some((chunk, rows)) = self.waiting.take() {
            self.hash.update(&chunk);
            self.bytes += chunk.len() as u64;
            self.rows += rows;
        }
        let mut details = self.export.details.take();
        details["format"] = json!(self.export.format.as_str());
        details["rows"] = json!(self.rows);
        details["bytes"] = json!(self.bytes);
        details["sha256"] = json!(hex(&self.hash.finalize_reset()));
        details["complete"] = json!(self.ended.is_none());
        let outcome = match self.ended {
            None => Outcome::Success,
            Some(ended) => {
                details["ended"] = json!(ended.as_str());
                Outcome::Failure
            }
        };
        let now = OffsetDateTime::now_utc();
        let event = self.export.ctx.event("audit.exported", outcome, now);
        self.export
            .state
            .audit()
            .submit(event.with_details(details));
    }
}

fn failed(error: sekisho_store::StoreError) -> Ended {
    tracing::error!(%error, "an export of the audit was cut short");
    Ended::Error
}

/// A CSV cell's text, before quotes.
fn cell(record: &AuditRecord, column: &str) -> String {
    if let Cell::Json(value) = record.cell(column) {
        return value.to_string();
    }
    match value(record, column) {
        Value::Null => String::new(),
        Value::String(text) => guarded(text),
        // A number or a truth value.
        other => other.to_string(),
    }
}

/// A spreadsheet runs a cell that starts like a formula, so such a one gets a
/// `'` in front; a negative number is none.
fn guarded(text: String) -> String {
    let formula = text.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']);
    let digits = text.strip_prefix('-').unwrap_or(&text);
    let number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    if formula && !number {
        format!("'{text}")
    } else {
        text
    }
}

/// One row by RFC 4180.
fn write_row(csv: &mut String, cells: impl Iterator<Item = String>) {
    for (n, cell) in cells.enumerate() {
        if n > 0 {
            csv.push(',');
        }
        if cell.contains([',', '"', '\r', '\n']) {
            csv.push('"');
            csv.push_str(&cell.replace('"', "\"\""));
            csv.push('"');
        } else {
            csv.push_str(&cell);
        }
    }
    csv.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use tokio_stream::StreamExt;

    use super::*;

    #[test]
    fn formulas_are_guarded_and_numbers_are_not() {
        for text in [
            "=1", "+1", "-1+1", "@a", "\ta", "\ra", "\na", "-", "+", "=", "--1", "-1.5",
        ] {
            assert_eq!(guarded(text.to_owned()), format!("'{text}"), "{text:?}");
        }
        for text in [
            "",
            "-32601",
            "-0",
            "32601",
            "a=1",
            "'=1",
            " =1",
            "2026-01-01",
        ] {
            assert_eq!(guarded(text.to_owned()), text, "{text:?}");
        }
    }

    #[test]
    fn cells_are_quoted_when_they_must_be() {
        let mut csv = String::new();
        let cells = ["a b", "", "a,b", "say \"x\"", "1\r\n2", "3\n4", "'=\"1\""];
        write_row(&mut csv, cells.into_iter().map(str::to_owned));
        assert_eq!(
            csv,
            "a b,,\"a,b\",\"say \"\"x\"\"\",\"1\r\n2\",\"3\n4\",\"'=\"\"1\"\"\"\r\n"
        );
    }

    #[tokio::test]
    async fn a_body_without_its_end_is_an_error() {
        for whole in [true, false] {
            let (chunks, parts) = mpsc::channel(2);
            let mut body = Parts(Some(parts));
            let chunk = Part::Chunk(Bytes::from_static(b"a"));
            chunks.send(chunk).await.unwrap_or_else(|_| panic!("open"));
            if whole {
                chunks
                    .send(Part::End)
                    .await
                    .unwrap_or_else(|_| panic!("open"));
            }
            drop(chunks);
            assert_eq!(body.next().await.unwrap().unwrap(), "a");
            match body.next().await {
                None => assert!(whole),
                Some(end) => assert!(end.is_err() && !whole),
            }
            assert!(body.next().await.is_none());
        }
    }
}
