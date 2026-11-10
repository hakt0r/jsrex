use std::collections::HashMap;
use std::io;

use rt_cells::{Cell, Commit, Watch};

pub(crate) struct CellsState {
    handles: HashMap<u32, Cell>,
    watches: HashMap<u32, WatchEntry>,
    next: u32,
}

struct WatchEntry {
    watch: Watch,
    handle: u32,
}

impl CellsState {
    pub(crate) fn new() -> Self {
        Self {
            handles: HashMap::new(),
            watches: HashMap::new(),
            next: 1,
        }
    }

    fn alloc(&mut self) -> u32 {
        let id = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        id
    }

    pub(super) fn insert(&mut self, cell: Cell) -> u32 {
        let handle = self.alloc();
        self.handles.insert(handle, cell);
        handle
    }

    pub(super) fn get(&self, handle: u32) -> io::Result<Cell> {
        self.handles
            .get(&handle)
            .cloned()
            .ok_or_else(unknown_handle)
    }

    pub(super) fn insert_watch(&mut self, watch: Watch, handle: u32) -> u32 {
        let id = self.alloc();
        self.watches.insert(id, WatchEntry { watch, handle });
        id
    }

    pub(super) fn drain(&self, id: u32) -> io::Result<Vec<Commit>> {
        let entry = self.watches.get(&id).ok_or_else(unknown_watch)?;
        entry.watch.drain()
    }

    pub(super) fn watch(&self, id: u32) -> io::Result<Watch> {
        self.watches
            .get(&id)
            .map(|entry| entry.watch.clone())
            .ok_or_else(unknown_watch)
    }

    pub(super) fn unwatch(&mut self, id: u32) {
        if let Some(entry) = self.watches.remove(&id) {
            entry.watch.close();
        }
    }

    pub(super) fn close(&mut self, handle: u32) {
        self.handles.remove(&handle);
        self.watches.retain(|_, entry| {
            let keep = entry.handle != handle;
            if !keep {
                entry.watch.close();
            }
            keep
        });
    }
}

fn unknown_handle() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "rt-cells: unknown cell handle")
}

fn unknown_watch() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "rt-cells: unknown watch handle")
}
