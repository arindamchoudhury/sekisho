//! Captures the log lines that name an `action` which the current thread
//! emits, for tests of what tells the operator and is no audit record.
//! Written with `tracing` alone: `tracing-subscriber` is not a dependency of
//! this crate.

#![allow(dead_code)] // each test file uses a different part

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, Once};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// One line: its fields, by name, as text.
pub type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
pub struct Log {
    lines: Arc<Mutex<Vec<Fields>>>,
}

struct Collect<'a>(&'a mut Fields);

impl Visit for Collect<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

thread_local! {
    /// Where this thread's events go, while a test captures.
    static SINK: RefCell<Option<Log>> = const { RefCell::new(None) };
}

/// The one subscriber of the test binary: it hands each line that names an
/// `action` to the capture of the thread that emitted it. A scoped subscriber per test
/// (`set_default`) loses events while other tests run, because `tracing`
/// caches whether a call site is enabled across threads.
struct Router;

impl Subscriber for Router {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.fields().field("action").is_some()
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        SINK.with(|sink| {
            if let Some(log) = sink.borrow().as_ref() {
                let mut fields = Fields::new();
                event.record(&mut Collect(&mut fields));
                log.lines.lock().unwrap().push(fields);
            }
        });
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// Ends the capture when dropped.
pub struct Capture;

impl Drop for Capture {
    fn drop(&mut self) {
        SINK.with(|sink| *sink.borrow_mut() = None);
    }
}

impl Log {
    /// Starts capturing what this thread emits until the guard is dropped.
    pub fn capture() -> (Self, Capture) {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            let _ = tracing::subscriber::set_global_default(Router);
        });
        let log = Self::default();
        SINK.with(|sink| *sink.borrow_mut() = Some(log.clone()));
        (log, Capture)
    }

    /// Everything captured so far.
    pub fn lines(&self) -> Vec<Fields> {
        self.lines.lock().unwrap().clone()
    }

    /// The captured lines of this `action`.
    pub fn of(&self, action: &str) -> Vec<Fields> {
        self.lines()
            .into_iter()
            .filter(|f| f.get("action").is_some_and(|a| a == action))
            .collect()
    }
}
