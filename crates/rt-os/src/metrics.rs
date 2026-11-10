//! Runtime metrics published as ordinary signals.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rt_ring::Reactor;
use rt_signals::{CellId, Signals, Source};

/// The four cells [`MetricsSource`] keeps fresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetricsCells {
    /// Open connections (reported by the networking layer).
    pub connections: CellId,
    /// Ops currently in flight on the ring (read from the reactor).
    pub in_flight_ops: CellId,
    /// Native cells the runtime is tracking (reported by the runtime).
    pub cells: CellId,
    /// Loop ticks observed by this source.
    pub ticks: CellId,
}

/// The counters behind [`MetricsCells`].
///
/// Every field is a lock-free atomic, so a hot path (accept, close, tick) can
/// bump one without coordinating with the loop that publishes it. `in_flight`
/// is not here: it is read straight off the [`Reactor`] at publish time, so it
/// can never drift from the ring's own accounting.
#[derive(Debug, Default)]
pub struct Metrics {
    connections: AtomicU64,
    cells: AtomicU64,
    ticks: AtomicU64,
}

impl Metrics {
    /// All counters at zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Report the current open-connection count.
    pub fn set_connections(&self, n: u64) {
        self.connections.store(n, Ordering::Relaxed);
    }

    /// Bump the open-connection count and return the new value.
    pub fn add_connection(&self) -> u64 {
        self.connections.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Drop the open-connection count by one (saturating at zero) and return
    /// the new value.
    pub fn remove_connection(&self) -> u64 {
        let mut cur = self.connections.load(Ordering::Relaxed);
        loop {
            let next = cur.saturating_sub(1);
            match self.connections.compare_exchange_weak(
                cur,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return next,
                Err(actual) => cur = actual,
            }
        }
    }

    /// The current open-connection count.
    pub fn connections(&self) -> u64 {
        self.connections.load(Ordering::Relaxed)
    }

    /// Report the number of native cells the runtime is tracking.
    pub fn set_cell_count(&self, n: u64) {
        self.cells.store(n, Ordering::Relaxed);
    }

    /// The reported cell count.
    pub fn cell_count(&self) -> u64 {
        self.cells.load(Ordering::Relaxed)
    }

    /// The number of ticks published so far.
    pub fn ticks(&self) -> u64 {
        self.ticks.load(Ordering::Relaxed)
    }

    /// Advance the tick counter and return the new value.
    fn bump_ticks(&self) -> u64 {
        self.ticks.fetch_add(1, Ordering::Relaxed) + 1
    }
}

/// Publishes [`Metrics`] into cells once per tick.
///
/// A value is written only when it changes, so an idle process does not churn
/// versions: a dashboard effect fires when a metric actually moves. `ticks` is
/// the exception by construction — it moves every tick.
#[derive(Debug)]
pub struct MetricsSource {
    cells: MetricsCells,
    metrics: Arc<Metrics>,
    reactor: Arc<Reactor>,
}

impl MetricsSource {
    /// A source publishing `metrics` and the reactor's in-flight count into
    /// `cells`.
    pub fn new(cells: MetricsCells, metrics: Arc<Metrics>, reactor: Arc<Reactor>) -> Self {
        Self {
            cells,
            metrics,
            reactor,
        }
    }

    /// The cells this source keeps fresh.
    pub fn cells(&self) -> MetricsCells {
        self.cells
    }

    /// Publish every metric. Called once per tick.
    pub fn poll_at(&mut self, signals: &mut Signals) {
        let connections = self.metrics.connections();
        let in_flight = self.reactor.in_flight() as u64;
        let cells = self.metrics.cell_count();
        let ticks = self.metrics.bump_ticks();

        publish(signals, self.cells.connections, connections);
        publish(signals, self.cells.in_flight_ops, in_flight);
        publish(signals, self.cells.cells, cells);
        publish(signals, self.cells.ticks, ticks);
    }
}

impl Source for MetricsSource {
    fn poll(&mut self, signals: &mut Signals) {
        self.poll_at(signals);
    }
}

/// `Signals::set` only when the value actually moved.
fn publish(signals: &mut Signals, cell: CellId, value: u64) {
    if signals.get::<u64>(cell).copied() != Some(value) {
        signals.set(cell, value);
    }
}
