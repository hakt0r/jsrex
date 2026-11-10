use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use super::{Conn, ConnId, Server};

struct StreamEntry {
    owner: u32,
    conn: Option<ConnId>,
    h2: Option<u32>,
    close_on_end: bool,
}

static STREAMS: OnceLock<Mutex<HashMap<u32, StreamEntry>>> = OnceLock::new();
static NEXT_STREAM: AtomicU32 = AtomicU32::new(1);

fn registry() -> &'static Mutex<HashMap<u32, StreamEntry>> {
    STREAMS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with_registry<T>(f: impl FnOnce(&mut HashMap<u32, StreamEntry>) -> T) -> Option<T> {
    let mut map = registry().lock().ok()?;
    Some(f(&mut map))
}

pub(crate) fn forget_stream(id: u32) {
    let _ = with_registry(|map| map.remove(&id));
}

pub(crate) fn bind_stream(id: u32, conn: Option<ConnId>, h2: Option<u32>, close_on_end: bool) {
    let _ = with_registry(|map| {
        let entry = map.entry(id).or_insert(StreamEntry {
            owner: 0,
            conn: None,
            h2: None,
            close_on_end: false,
        });
        entry.conn = conn;
        entry.h2 = h2;
        entry.close_on_end = close_on_end;
    });
}

fn finish_stream(owner: u32, id: u32) -> Option<bool> {
    with_registry(|map| {
        if !map.get(&id).is_some_and(|entry| entry.owner == owner) {
            return None;
        }
        map.remove(&id).map(|entry| entry.close_on_end)
    })
    .flatten()
}

fn stream_target(owner: u32, id: u32) -> Option<(Option<ConnId>, Option<u32>)> {
    with_registry(|map| {
        map.get(&id)
            .filter(|entry| entry.owner == owner)
            .map(|entry| (entry.conn, entry.h2))
    })
    .flatten()
}

/// Whether any live response stream is bound to `cid` (handoff must refuse).
pub(crate) fn stream_on_conn(cid: ConnId) -> bool {
    with_registry(|map| map.values().any(|entry| entry.conn == Some(cid))).unwrap_or(false)
}

impl Server {
    /// Allocate a single-use id for a streaming response body.
    pub fn stream_open(&self, owner: u32) -> u32 {
        let id = NEXT_STREAM.fetch_add(1, Ordering::Relaxed);
        let id = if id == 0 {
            NEXT_STREAM.fetch_add(1, Ordering::Relaxed)
        } else {
            id
        };
        let _ = with_registry(|map| {
            map.insert(
                id,
                StreamEntry {
                    owner,
                    conn: None,
                    h2: None,
                    close_on_end: false,
                },
            )
        });
        id
    }

    /// How many body bytes stream `id` may accept right now. `usize::MAX` means
    /// the stream or its connection is gone, so JS can cancel its reader.
    pub fn stream_credit(&self, owner: u32, id: u32) -> usize {
        let Some((Some(cid), h2)) = stream_target(owner, id) else {
            return usize::MAX;
        };
        let Some(conn) = self.conns.get(&cid) else {
            return usize::MAX;
        };
        match h2 {
            Some(stream) => conn
                .h2
                .as_ref()
                .and_then(|state| state.conn.stream_credit(stream))
                .unwrap_or(usize::MAX),
            None => Self::stream_h1_credit(conn),
        }
    }

    /// Queue one chunk of stream `id`'s body. Returns the accepted prefix length;
    /// `-1` means the stream or its connection is gone.
    pub fn stream_write(&mut self, owner: u32, id: u32, data: &[u8], end: bool) -> i32 {
        let Some((Some(cid), h2)) = stream_target(owner, id) else {
            return -1;
        };
        let Some(mut conn) = self.conns.remove(&cid) else {
            forget_stream(id);
            return -1;
        };
        let plain = h2.is_none();

        let result = match h2 {
            Some(stream) => match conn.h2.as_mut() {
                Some(state) => state.conn.write_stream_data(stream, data, end),
                None => None,
            },
            None => self.write_h1(&mut conn, data, end),
        };
        self.conns.insert(cid, conn);

        match result {
            Some(accepted) => {
                if end && accepted == data.len() {
                    if finish_stream(owner, id) == Some(true) {
                        if let Some(conn) = self.conns.get_mut(&cid) {
                            conn.close_after_flush = true;
                        }
                    }
                }
                self.flush_now();
                accepted as i32
            }
            None => {
                forget_stream(id);
                if plain {
                    if let Some(conn) = self.conns.get_mut(&cid) {
                        conn.close_after_flush = true;
                    }
                }
                self.flush_now();
                -1
            }
        }
    }

    /// Abort a stream. HTTP/2 resets it; HTTP/1.1 closes the connection, since a
    /// chunked body has no in-band error signal.
    pub fn stream_cancel(&mut self, owner: u32, id: u32) {
        let Some((conn, h2)) = with_registry(|map| {
            if !map.get(&id).is_some_and(|entry| entry.owner == owner) {
                return None;
            }
            map.remove(&id).map(|entry| (entry.conn, entry.h2))
        })
        .flatten() else {
            return;
        };
        let Some(cid) = conn else {
            return;
        };
        if let Some(mut state) = self.conns.remove(&cid) {
            match h2 {
                Some(stream) => {
                    if let Some(h2) = state.h2.as_mut() {
                        h2.conn.reset_stream(stream);
                    }
                }
                None => state.close_after_flush = true,
            }
            self.conns.insert(cid, state);
        }
        self.flush_now();
    }

    /// Drop every stream opened by `owner` (a server is closing).
    pub fn stream_close_all(&mut self, owner: u32) {
        let ids: Vec<u32> = with_registry(|map| {
            map.iter()
                .filter(|(_, entry)| entry.owner == owner)
                .map(|(id, _)| *id)
                .collect()
        })
        .unwrap_or_default();
        for id in ids {
            self.stream_cancel(owner, id);
        }
    }

    fn write_h1(&mut self, conn: &mut Conn, data: &[u8], end: bool) -> Option<usize> {
        let accepted = Self::stream_h1_credit(conn).min(data.len());
        if accepted == 0 && !(end && data.is_empty()) {
            return Some(0);
        }
        let complete = accepted == data.len();
        let terminal = end && complete;
        match self.enqueue_stream_chunk(conn, &data[..accepted], terminal) {
            Ok(()) => Some(accepted),
            Err(_) => None,
        }
    }
}
