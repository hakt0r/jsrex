//! `envSignal`: observe an environment variable.
//!
//! Linux has no notification for environment changes (they are process-local
//! memory), so there is nothing to arm on the ring. This source re-reads the
//! variable on every tick and pushes an update only when the value actually
//! changes. That means a change made *by this process* is observed on the next
//! tick; `envSignal` cannot observe changes made by another process (those do
//! not affect us in any case).

use std::ffi::OsString;

use rt_signals::{CellId, Signals, Source};

/// Read an environment variable as a lossy UTF-8 string.
pub fn env(key: &str) -> Option<String> {
    std::env::var_os(key).map(|v| v.to_string_lossy().into_owned())
}

/// A reactive view of one environment variable.
///
/// The cell holds `Option<OsString>` — the raw value, or `None` when unset.
pub struct EnvSignal {
    cell: CellId,
    key: OsString,
    last: Option<OsString>,
}

impl EnvSignal {
    /// Allocate a cell for `key`, seeded with its current value.
    pub fn new(signals: &mut Signals, key: impl Into<OsString>) -> Self {
        let key = key.into();
        let initial = std::env::var_os(&key);
        let cell = signals.alloc(initial.clone());
        EnvSignal {
            cell,
            key,
            last: initial,
        }
    }

    /// The cell this signal writes into.
    pub fn cell(&self) -> CellId {
        self.cell
    }

    /// The observed key.
    pub fn key(&self) -> &OsString {
        &self.key
    }

    /// The current value held by the cell.
    pub fn value<'a>(&self, signals: &'a Signals) -> Option<&'a OsString> {
        signals
            .get::<Option<OsString>>(self.cell)
            .and_then(|v| v.as_ref())
    }

    /// Re-read the variable; push an update if it changed since the last read.
    /// Returns whether an update was pushed.
    pub fn refresh(&mut self, signals: &mut Signals) -> bool {
        let now = std::env::var_os(&self.key);
        if now == self.last {
            return false;
        }
        self.last = now.clone();
        signals.set(self.cell, now);
        true
    }
}

impl Source for EnvSignal {
    fn poll(&mut self, signals: &mut Signals) {
        let _ = self.refresh(signals);
    }
}
