//! A process-wide registry of *shared* signal cells.
//!
//! A shared signal is one named cell living in a single process-wide map. Every
//! runtime that opens the name holds a local mirror cell and re-reads the shared
//! version on its tick: a write bumps the shared version, and the next tick's
//! [`sync`] mirrors it into the runtime's update buffer through [`Signals::set`].
//! A shared signal is thus still an ordinary cell the JS side can watch, and the
//! batch-per-drain rule (`contracts.md` §4) holds — one drain, one effect flush.
//!
//! Base crate: `std` only (`OnceLock`/`Mutex`), no dependency on a worker crate,
//! so this is the whole cross-thread surface. The per-thread fast path is
//! untouched: only a runtime that called [`open`] pays the once-per-tick check.

use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::cells::{CellId, Signals};

/// The value a shared cell carries: a scalar (number/boolean) or a frame
/// descriptor into the shared bus segment.
///
/// The bytes live once in the segment; a frame is just `(offset, len)`, so
/// mirroring a change to N subscribers clones two integers and every fetch is a
/// view over the segment, never a copy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SharedValue {
    Number(f64),
    Bool(bool),
    Frame { offset: u32, len: u32 },
}

/// One named shared cell: its latest value and a monotonic version.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedCell {
    value: SharedValue,
    version: u64,
}

impl SharedCell {
    pub fn value(&self) -> SharedValue {
        self.value.clone()
    }

    pub fn version(&self) -> u64 {
        self.version
    }
}

/// A runtime's mirror of one shared cell: the local cell its tick writes into,
/// the shared name it tracks, and the shared version already applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedWatch {
    name: String,
    cell: CellId,
    seen: u64,
}

/// The process-wide map of shared cells.
#[derive(Debug, Default)]
pub struct SharedRegistry {
    cells: HashMap<String, SharedCell>,
}

impl SharedRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The current cell for `name`, if any.
    pub fn get(&self, name: &str) -> Option<SharedCell> {
        self.cells.get(name).cloned()
    }

    /// Create `name` with `initial` if absent; returns the resulting cell. A
    /// later open of the same name returns the existing cell and ignores
    /// `initial`, so the first opener owns the seed and every runtime agrees.
    pub fn open(&mut self, name: &str, initial: SharedValue) -> SharedCell {
        self.cells
            .entry(name.to_string())
            .or_insert(SharedCell {
                value: initial,
                version: 0,
            })
            .clone()
    }

    /// Store `value` under `name`, bumping its version. `None` if nothing is
    /// open under `name` — a write can never invent a cell.
    pub fn write(&mut self, name: &str, value: SharedValue) -> Option<SharedCell> {
        let cell = self.cells.get_mut(name)?;
        cell.value = value;
        cell.version += 1;
        Some(cell.clone())
    }

    /// Store `value` under `name` and hand back the value it replaced, so an
    /// owned frame can be released. `None` when nothing is open under `name`.
    pub fn replace(&mut self, name: &str, value: SharedValue) -> Option<SharedValue> {
        let cell = self.cells.get_mut(name)?;
        let previous = std::mem::replace(&mut cell.value, value);
        cell.version += 1;
        Some(previous)
    }
}

/// The single registry every runtime of this process shares.
pub fn registry() -> &'static Mutex<SharedRegistry> {
    static REGISTRY: OnceLock<Mutex<SharedRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(SharedRegistry::new()))
}

/// Lock the registry, ignoring a poisoned lock: a panicking holder must not
/// wedge shared signals for every other runtime.
pub fn lock() -> MutexGuard<'static, SharedRegistry> {
    registry().lock().unwrap_or_else(PoisonError::into_inner)
}

/// Open `name` for this runtime: create it in the process registry if absent,
/// mirror it into a local cell, and track it for the tick. A repeated open
/// returns the existing local cell, so a runtime holds one mirror per name.
pub fn open(
    watches: &mut Vec<SharedWatch>,
    signals: &mut Signals,
    name: &str,
    initial: SharedValue,
) -> CellId {
    if let Some(watch) = watches.iter().find(|watch| watch.name == name) {
        return watch.cell;
    }
    let shared = lock().open(name, initial);
    bind(watches, signals, name, shared)
}

/// Like [`open`], but the seed is produced only when `name` is absent, while
/// the registry lock is held. A byte signal needs to allocate its frame in the
/// bus before seeding, and must not allocate a second frame when another
/// runtime already opened the name.
pub fn open_with(
    watches: &mut Vec<SharedWatch>,
    signals: &mut Signals,
    name: &str,
    seed: impl FnOnce() -> io::Result<SharedValue>,
) -> io::Result<CellId> {
    if let Some(watch) = watches.iter().find(|watch| watch.name == name) {
        return Ok(watch.cell);
    }
    let mut registry = lock();
    let shared = match registry.get(name) {
        Some(cell) => cell,
        None => registry.open(name, seed()?),
    };
    Ok(bind(watches, signals, name, shared))
}

/// Store `value` under `name` on the shared registry. Returns the new shared
/// version, or `None` when nothing is open under `name`.
pub fn write(name: &str, value: SharedValue) -> Option<u64> {
    lock().write(name, value).map(|cell| cell.version)
}

/// Store `value` under `name`, returning the value it replaced so the caller
/// can release the superseded frame. `None` when nothing is open under `name`.
pub fn replace(name: &str, value: SharedValue) -> Option<SharedValue> {
    lock().replace(name, value)
}

fn bind(
    watches: &mut Vec<SharedWatch>,
    signals: &mut Signals,
    name: &str,
    shared: SharedCell,
) -> CellId {
    let cell = signals.alloc(shared.value());
    watches.push(SharedWatch {
        name: name.to_string(),
        cell,
        seen: shared.version,
    });
    cell
}

/// Mirror every advanced shared cell into `signals`' update buffer.
///
/// Called once per tick, before the buffer is drained, so a whole tick's shared
/// changes land in the runtime's single batch. Takes the registry lock only to
/// read; it never waits on another runtime, and a runtime with no shared watches
/// returns before it touches the lock at all.
pub fn sync(watches: &mut [SharedWatch], signals: &mut Signals) {
    if watches.is_empty() {
        return;
    }
    let registry = lock();
    for watch in watches.iter_mut() {
        let Some(shared) = registry.get(&watch.name) else {
            continue;
        };
        if shared.version <= watch.seen {
            continue;
        }
        watch.seen = shared.version;
        signals.set(watch.cell, shared.value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Update;

    #[test]
    fn a_second_byte_write_reports_the_previous_frame() {
        let mut registry = SharedRegistry::new();
        let first = SharedValue::Frame { offset: 10, len: 3 };
        registry.open("bytes", first);

        let next = SharedValue::Frame { offset: 20, len: 4 };
        assert_eq!(registry.replace("bytes", next), Some(first));
        assert_eq!(registry.get("bytes").map(|cell| cell.value()), Some(next));
    }

    #[test]
    fn a_write_bumps_the_version_and_ignores_a_second_open() {
        let mut registry = SharedRegistry::new();
        let first = registry.open("counter", SharedValue::Number(0.0));
        assert_eq!(first.version(), 0);

        let again = registry.open("counter", SharedValue::Number(99.0));
        assert_eq!(
            again.value(),
            SharedValue::Number(0.0),
            "the first seed wins"
        );

        let written = registry.write("counter", SharedValue::Number(7.0));
        assert_eq!(
            written.map(|cell| cell.value()),
            Some(SharedValue::Number(7.0))
        );
        assert_eq!(registry.get("counter").map(|cell| cell.version()), Some(1));
    }

    #[test]
    fn a_write_to_an_unknown_name_is_a_no_op() {
        let mut registry = SharedRegistry::new();
        assert_eq!(registry.write("ghost", SharedValue::Bool(true)), None);
        assert_eq!(registry.get("ghost"), None);
    }

    #[test]
    fn two_runtimes_see_one_write_in_a_single_drain() {
        let name = "two-runtimes";
        let mut a = Signals::new();
        let mut b = Signals::new();
        let mut a_watches = Vec::new();
        let mut b_watches = Vec::new();

        let a_cell = open(&mut a_watches, &mut a, name, SharedValue::Number(1.0));
        let b_cell = open(&mut b_watches, &mut b, name, SharedValue::Number(1.0));
        assert_eq!(
            a.get::<SharedValue>(a_cell),
            Some(&SharedValue::Number(1.0))
        );
        assert_eq!(
            b.get::<SharedValue>(b_cell),
            Some(&SharedValue::Number(1.0))
        );

        // A does not mirror its own write through the tick; only B must observe.
        assert_eq!(write(name, SharedValue::Number(42.0)), Some(1));

        sync(&mut b_watches, &mut b);
        assert_eq!(
            b.drain(),
            vec![Update {
                cell: b_cell,
                version: 1
            }],
            "one shared change => one update, in one drain"
        );
        assert_eq!(
            b.get::<SharedValue>(b_cell),
            Some(&SharedValue::Number(42.0))
        );
        sync(&mut b_watches, &mut b);
        assert!(b.drain().is_empty(), "no second update without a new write");
    }
}
