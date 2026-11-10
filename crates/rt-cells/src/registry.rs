use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use crate::cell::{self, Cell, CellInner};
use crate::dirlock::DirLock;
use crate::id::CellId;
use crate::options::OpenOptions;

pub struct Cells;

impl Cells {
    pub fn open(id: CellId, options: OpenOptions) -> io::Result<Cell> {
        open(id, options)
    }
}

pub fn open(id: CellId, options: OpenOptions) -> io::Result<Cell> {
    let _serial = lock_open();
    if let Some(inner) = live(&id) {
        if options.exclusive {
            return Err(already_open(&id));
        }
        return Ok(Cell::from_inner(inner));
    }
    let dir = if options.memory {
        None
    } else {
        Some(id.dir(&options.state_root()?))
    };
    let dir_lock = acquire_lock(&options, dir.as_deref())?;
    let inner = Arc::new(cell::load(id.clone(), dir, dir_lock, &options)?);
    let mut registry = lock_registry();
    if let Some(existing) = registry.get(&id).and_then(Weak::upgrade) {
        return Ok(Cell::from_inner(existing));
    }
    registry.insert(id, Arc::downgrade(&inner));
    Ok(Cell::from_inner(inner))
}

pub(crate) fn live(id: &CellId) -> Option<Arc<CellInner>> {
    let mut registry = lock_registry();
    match registry.get(id).and_then(Weak::upgrade) {
        Some(inner) => Some(inner),
        None => {
            registry.remove(id);
            None
        }
    }
}

fn already_open(id: &CellId) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!(
            "rt-cells: cell {}/{} is already open in this process",
            id.class, id.id
        ),
    )
}

pub(crate) fn remove_if_same(id: &CellId, inner: &Arc<CellInner>) {
    let mut registry = lock_registry();
    let same = registry
        .get(id)
        .and_then(Weak::upgrade)
        .is_some_and(|existing| Arc::ptr_eq(&existing, inner));
    if same {
        registry.remove(id);
    }
}

fn acquire_lock(options: &OpenOptions, dir: Option<&Path>) -> io::Result<Option<DirLock>> {
    if options.memory {
        return Ok(None);
    }
    dir.map(DirLock::acquire).transpose()
}

type Registry = HashMap<CellId, Weak<CellInner>>;

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn lock_registry() -> MutexGuard<'static, Registry> {
    registry().lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_open() -> MutexGuard<'static, ()> {
    static OPEN: OnceLock<Mutex<()>> = OnceLock::new();
    OPEN.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}
