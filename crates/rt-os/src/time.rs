//! `timeSignal(ms)` — a periodic tick cell.

use std::time::{Duration, Instant};

use rt_signals::{CellId, Signals, Source, TimerSource};

/// A `timeSignal(ms)`: a cell whose value counts elapsed ticks.
///
/// Built directly on [`rt_signals::TimerSource`] rather than on a ring timeout.
///
/// # Why `TimerSource` and not `Op::Timeout`
///
/// The per-tick batch (CONTRACTS §4) is the thing that has to be composed with,
/// and `TimerSource` composes with it perfectly:
///
/// * It is already a [`Source`]: on each tick it is handed `&mut Signals` and
///   writes through `Signals::set`, which assigns the version and queues the
///   update. Nothing else is needed.
/// * It uses **no ring slot, no `OpId`, and no re-arm**. A ring timeout is a
///   single-shot op, so every tick would cost a submission, an `OpId`→cell
///   bookkeeping entry, and a re-submit inside the drain; a hundred timers
///   would consume a hundred in-flight ring slots and could starve real I/O.
/// * It is **deterministic**: [`TimeSignal::tick_at`] takes an explicit `now`,
///   so the schedule is testable without a runtime (as `rt-signals` already
///   demonstrates) and missed intervals coalesce inside the same tick instead
///   of producing a burst of separate completions.
/// * It keeps timers working even when the ring is saturated, because it never
///   competes for ring capacity.
///
/// The ring path is still what *wakes* the loop between ticks; the timer simply
/// reads the clock when the loop is already awake.
pub struct TimeSignal {
    inner: TimerSource,
}

impl std::fmt::Debug for TimeSignal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimeSignal")
            .field("cell", &self.cell())
            .field("interval", &self.interval())
            .finish()
    }
}

impl TimeSignal {
    /// A timer that first ticks one `interval` after `start`.
    ///
    /// # Panics
    ///
    /// Panics if `interval` is zero (see [`TimerSource::new`]).
    pub fn new(cell: CellId, interval: Duration, start: Instant) -> Self {
        Self {
            inner: TimerSource::new(cell, interval, start),
        }
    }

    /// The cell this timer writes to.
    pub fn cell(&self) -> CellId {
        self.inner.cell()
    }

    /// The tick interval.
    pub fn interval(&self) -> Duration {
        self.inner.interval()
    }

    /// Tick once per elapsed interval relative to `now`, catching up across
    /// missed intervals. Each tick writes the new count through `Signals::set`.
    pub fn tick_at(&mut self, now: Instant, signals: &mut Signals) {
        self.inner.poll_at(now, signals);
    }
}

impl Source for TimeSignal {
    fn poll(&mut self, signals: &mut Signals) {
        self.inner.poll(signals);
    }
}
