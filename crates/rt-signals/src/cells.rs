use std::any::Any;

use crate::buffer::{Update, UpdateBuffer};

/// Identifier of a native cell slot.
pub type CellId = u32;

/// A fixed native slot: a value plus a monotonic version counter.
///
/// Cheap values live here directly; richer values are fetched lazily by JS
/// when [`Cell::version`] moves, so the cell itself stays cheap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell<T> {
    value: T,
    version: u64,
}

impl<T> Cell<T> {
    /// A cell whose version starts at 0.
    pub fn new(value: T) -> Self {
        Self { value, version: 0 }
    }

    pub fn value(&self) -> &T {
        &self.value
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// Store a new value and bump the version. Returns the new version.
    pub fn set(&mut self, value: T) -> u64 {
        self.value = value;
        self.version += 1;
        self.version
    }
}

/// A type-erased slot behind a [`CellId`]: the boxed value plus its version.
struct Slot {
    value: Box<dyn Any + Send>,
    version: u64,
}

/// The native cell registry plus the per-thread [`UpdateBuffer`].
///
/// Cells are fixed slots handed out by [`alloc`](Signals::alloc); their slots
/// are never reclaimed, so a [`CellId`] stays valid for the life of the
/// registry. Values are type-erased, so a single registry holds cells of many
/// types while [`set`](Signals::set) keeps each slot's version monotonic and
/// lets [`drain`](Signals::drain) pull the whole tick's batch in one call.
pub struct Signals {
    slots: Vec<Slot>,
    buffer: UpdateBuffer,
}

impl Signals {
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            buffer: UpdateBuffer::new(),
        }
    }

    /// Allocate a fresh cell holding `value`. Its version starts at 0.
    ///
    /// # Panics
    ///
    /// Panics if the `CellId` space (`u32`) is exhausted. This is unreachable
    /// in practice but keeps the id arithmetic honest.
    pub fn alloc<T: 'static + Send>(&mut self, value: T) -> CellId {
        let id = CellId::try_from(self.slots.len()).expect("rt-signals: cell id space exhausted");
        self.slots.push(Slot {
            value: Box::new(value),
            version: 0,
        });
        id
    }

    /// Read a cell's current value, or `None` if `id` is unknown or the slot
    /// holds a different type.
    pub fn get<T: 'static + Send>(&self, id: CellId) -> Option<&T> {
        self.slots.get(id as usize)?.value.downcast_ref::<T>()
    }

    /// Store a new value, bump the cell's version, and queue an [`Update`] for
    /// the next [`drain`](Signals::drain). Returns the new version.
    ///
    /// # Panics
    ///
    /// Panics if `id` is unknown or the slot holds a different type — both are
    /// programming errors, not runtime conditions.
    pub fn set<T: 'static + Send>(&mut self, id: CellId, value: T) -> u64 {
        let slot = self
            .slots
            .get_mut(id as usize)
            .unwrap_or_else(|| panic!("rt-signals: set on unknown cell {id}"));
        *slot
            .value
            .downcast_mut::<T>()
            .unwrap_or_else(|| panic!("rt-signals: set on cell {id} with a mismatched type")) =
            value;
        slot.version += 1;
        let version = slot.version;
        self.buffer.push(Update { cell: id, version });
        version
    }

    /// The underlying update buffer. [`set`](Signals::set) is the intended way
    /// to enqueue an update; this accessor exists for the drain path and for
    /// tests that need to observe the buffer directly.
    pub fn buffer(&mut self) -> &mut UpdateBuffer {
        &mut self.buffer
    }

    /// The once-per-tick batch: take everything pending, leaving the buffer
    /// empty. A second call yields nothing.
    pub fn drain(&mut self) -> Vec<Update> {
        self.buffer.drain()
    }
}

impl Default for Signals {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_version_is_monotonic() {
        let mut cell = Cell::new(0u32);
        assert_eq!(cell.version(), 0);
        assert_eq!(cell.set(1), 1);
        assert_eq!(cell.set(2), 2);
        assert_eq!(*cell.value(), 2);
        assert_eq!(cell.version(), 2);
    }

    #[test]
    fn signals_version_is_monotonic() {
        let mut signals = Signals::new();
        let cell = signals.alloc(0i64);
        assert_eq!(signals.get::<i64>(cell), Some(&0));
        assert_eq!(signals.set(cell, 1i64), 1);
        assert_eq!(signals.set(cell, 2i64), 2);
        assert_eq!(signals.set(cell, 3i64), 3);
        assert_eq!(signals.get::<i64>(cell), Some(&3));
    }

    #[test]
    fn signals_set_drain_roundtrips() {
        use crate::buffer::Update;

        let mut signals = Signals::new();
        let a = signals.alloc(10u32);
        let b = signals.alloc(String::from("hi"));

        // Two cells, two different types, live in the same registry.
        assert_eq!(signals.get::<u32>(a), Some(&10));
        assert_eq!(signals.get::<String>(b).map(String::as_str), Some("hi"));
        assert_eq!(
            signals.get::<String>(a),
            None,
            "wrong type does not downcast"
        );
        assert_eq!(signals.get::<u32>(999), None, "unknown id reads as None");

        let va = signals.set(a, 42u32);
        let vb = signals.set(b, String::from("bye"));

        let drained = signals.drain();
        assert_eq!(
            drained,
            vec![
                Update {
                    cell: a,
                    version: va
                },
                Update {
                    cell: b,
                    version: vb
                },
            ]
        );
        assert_eq!(signals.get::<u32>(a), Some(&42));
        assert!(signals.drain().is_empty(), "a second drain yields nothing");
    }
}
