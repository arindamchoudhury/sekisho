//! What Sekisho logs, and how much: at the level `SEKISHO_LOG` names, until
//! an admin sets another (D354).

use std::sync::{Mutex, PoisonError};

use sekisho_store::LogLevel;
use tracing::level_filters::LevelFilter;
use tracing::{Level, Subscriber};
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{Registry, fmt, reload};

use crate::config::ConfigError;

/// Changes the level while Sekisho runs.
pub struct LogHandle {
    levels: reload::Handle<Targets, Registry>,
    /// The variable's level, for when no admin set one.
    variable: LogLevel,
    in_use: Mutex<LogLevel>,
}

impl LogHandle {
    /// Logs at `stored`, the level an admin set, or at the variable's when
    /// there is none.
    pub fn apply(&self, stored: Option<LogLevel>) {
        let level = stored.unwrap_or(self.variable);
        let mut in_use = self.in_use.lock().unwrap_or_else(PoisonError::into_inner);
        // A reload makes every log line's check anew: only for a change. It
        // fails only once the subscriber is gone, and the log with it.
        if *in_use != level && self.levels.reload(targets(level)).is_ok() {
            *in_use = level;
        }
    }
}

/// Starts the log on standard output, at the level `variable` (the value of
/// `SEKISHO_LOG`) names: `info` when it is unset or blank.
pub fn init(variable: Option<&str>) -> Result<LogHandle, ConfigError> {
    let (subscriber, handle) = subscriber(level_of(variable)?, std::io::stdout);
    subscriber.init();
    Ok(handle)
}

/// The level `SEKISHO_LOG` names: `info` when it is unset or blank.
fn level_of(variable: Option<&str>) -> Result<LogLevel, ConfigError> {
    match variable {
        Some(word) if !word.trim().is_empty() => {
            LogLevel::parse(word).ok_or_else(|| ConfigError::Invalid {
                name: "SEKISHO_LOG",
                reason: "use error, warn, info or debug".to_owned(),
            })
        }
        _ => Ok(LogLevel::Info),
    }
}

/// A log on `writer` at `level`, not yet installed, and what changes it.
pub fn subscriber<W>(level: LogLevel, writer: W) -> (impl Subscriber + Send + Sync, LogHandle)
where
    W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
{
    // The filter is the whole subscriber's, not the output layer's: a
    // per-layer filter (`with_filter`) lost some of the hook's lines in the
    // e2e stack.
    let (filter, levels) = reload::Layer::new(targets(level));
    let subscriber = tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(writer));
    let handle = LogHandle {
        levels,
        variable: level,
        in_use: Mutex::new(level),
    };
    (subscriber, handle)
}

/// Sekisho's own lines and the audit's at `level`. The libraries' never below
/// `info`: their `debug` lines can hold what a request or an answer does. The
/// e2e build always shows the hook's `debug` line about each request's
/// client, which its tests read.
fn targets(level: LogLevel) -> Targets {
    let own = filter(level);
    let levels = Targets::new()
        .with_default(own.min(LevelFilter::INFO))
        // A prefix: every `sekisho_*` crate.
        .with_target("sekisho", own)
        .with_target("audit", own);
    if cfg!(feature = "e2e") {
        levels.with_target(sekisho_hooks::context::LOG_TARGET, Level::DEBUG)
    } else {
        levels
    }
}

fn filter(level: LogLevel) -> LevelFilter {
    match level {
        LogLevel::Error => LevelFilter::ERROR,
        LogLevel::Warn => LevelFilter::WARN,
        LogLevel::Info => LevelFilter::INFO,
        LogLevel::Debug => LevelFilter::DEBUG,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_names_the_level() {
        for unset in [None, Some(""), Some(" ")] {
            assert_eq!(level_of(unset).unwrap(), LogLevel::Info, "{unset:?}");
        }
        assert_eq!(level_of(Some("debug")).unwrap(), LogLevel::Debug);
        assert!(level_of(Some("inof")).is_err());
    }
}
