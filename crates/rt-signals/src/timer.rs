use std::time::{Duration, Instant};

use crate::cells::{CellId, Signals};
use crate::source::Source;

/// A pure timer source: no ring, no async runtime. On each elapsed interval it
/// ticks its cell by one via [`Signals::set`], so the registry owns the version.
///
/// The cell must hold a `u64`; its value is the number of ticks fired so far.
/// `poll_at` takes an explicit `now`, which keeps the schedule deterministic in
/// tests; [`Source::poll`] is the live entry point.
pub struct TimerSource {
    cell: CellId,
    interval: Duration,
    next: Instant,
    ticks: u64,
}

impl TimerSource {
    /// A timer for `cell` that first ticks one `interval` after `start`.
    ///
    /// # Panics
    ///
    /// Panics if `interval` is zero (an interval timer with no interval would
    /// never make progress).
    pub fn new(cell: CellId, interval: Duration, start: Instant) -> Self {
        assert!(
            !interval.is_zero(),
            "rt-signals: TimerSource interval must be > 0"
        );
        Self {
            cell,
            interval,
            next: start + interval,
            ticks: 0,
        }
    }

    pub fn cell(&self) -> CellId {
        self.cell
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Tick once per elapsed interval relative to `now`, catching up if several
    /// intervals have passed. Each tick writes the new tick count through
    /// [`Signals::set`], so the registry assigns the version.
    pub fn poll_at(&mut self, now: Instant, signals: &mut Signals) {
        while now >= self.next {
            self.ticks += 1;
            signals.set(self.cell, self.ticks);
            self.next += self.interval;
        }
    }
}

impl Source for TimerSource {
    fn poll(&mut self, signals: &mut Signals) {
        self.poll_at(Instant::now(), signals);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Update;

    #[test]
    fn timer_writes_through_registry_versions() {
        let t0 = Instant::now();
        let interval = Duration::from_millis(100);
        let mut signals = Signals::new();
        let cell = signals.alloc(0u64);
        let mut timer = TimerSource::new(cell, interval, t0);

        // Prime the cell so its version runs ahead of the timer's tick count;
        // if the timer invented versions they would collide with the ticks.
        assert_eq!(signals.set(cell, 123u64), 1);
        signals.drain();

        // Nothing before the interval elapses.
        timer.poll_at(t0, &mut signals);
        timer.poll_at(t0 + Duration::from_millis(99), &mut signals);
        assert!(signals.drain().is_empty(), "no ticks before the interval");

        // First tick at `interval`: value is tick 1, version is registry-assigned.
        timer.poll_at(t0 + interval, &mut signals);
        assert_eq!(signals.drain(), vec![Update { cell, version: 2 }]);
        assert_eq!(signals.get::<u64>(cell), Some(&1));

        // One further interval, and no runaway catch-up.
        timer.poll_at(t0 + Duration::from_millis(250), &mut signals);
        assert_eq!(signals.get::<u64>(cell), Some(&2));
        assert_eq!(signals.drain(), vec![Update { cell, version: 3 }]);

        // Catching up across three missed intervals is three sets, so three
        // registry-assigned versions (4, 5, 6) and a value of tick 5.
        timer.poll_at(t0 + Duration::from_millis(550), &mut signals);
        assert_eq!(signals.get::<u64>(cell), Some(&5));
        assert_eq!(
            signals.drain(),
            vec![
                Update { cell, version: 4 },
                Update { cell, version: 5 },
                Update { cell, version: 6 },
            ]
        );
    }
}
