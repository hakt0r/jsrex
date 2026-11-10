mod tcp;
mod tx;
mod udp;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::reply::{error_response, response, FORMERR, NOTIMP};
use crate::wire::{decode, QueryError};
use crate::zone::Db;

pub use tcp::{bind as bind_tcp, serve as serve_tcp};
pub use udp::{UdpListener, serve as serve_udp};

#[derive(Default)]
pub struct Stats {
    pub udp_queries: AtomicU64,
    pub udp_responses: AtomicU64,
    pub udp_drops: AtomicU64,
    pub tcp_connections: AtomicU64,
    pub tcp_queries: AtomicU64,
    pub cell_applies: AtomicU64,
    pub cell_failures: AtomicU64,
}

pub struct Shared {
    db: RwLock<Arc<Db>>,
    shutdown: AtomicBool,
    pub serving_seq: AtomicU64,
    pub stats: Stats,
}

impl Shared {
    pub fn new(db: Db) -> Self {
        Self {
            db: RwLock::new(Arc::new(db)),
            shutdown: AtomicBool::new(false),
            serving_seq: AtomicU64::new(0),
            stats: Stats::default(),
        }
    }

    pub fn current(&self) -> Arc<Db> {
        match self.db.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    pub fn install(&self, db: Db, seq: u64) {
        let next = Arc::new(db);
        match self.db.write() {
            Ok(mut guard) => *guard = next,
            Err(poisoned) => *poisoned.into_inner() = next,
        }
        self.serving_seq.store(seq, Ordering::SeqCst);
    }

    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    pub fn stopped(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }
}

pub fn handle(message: &[u8], db: &Db, tcp: bool) -> Vec<u8> {
    let query = match decode(message) {
        Ok(query) => query,
        Err(QueryError::Format { id }) => return error_response(id, 0, FORMERR),
        Err(QueryError::NotImplemented { id, flags }) => {
            return error_response(Some(id), flags, NOTIMP)
        }
    };
    let max = if tcp {
        65_535
    } else {
        query
            .edns
            .map(|edns| edns.udp_size.clamp(512, 1232) as usize)
            .unwrap_or(512)
    };
    let answer = db.lookup(&query.qname, query.qtype);
    response(&query, &answer, max)
}
