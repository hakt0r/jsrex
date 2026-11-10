//! Shared test plumbing for the rt-workers integration tests.

use std::collections::HashSet;
use std::net::TcpListener;
use std::sync::{Mutex, OnceLock};

/// A port that was free a moment ago, never handed out twice in this process.
///
/// A bare bind-to-zero races under parallel tests: the OS can hand two tests the
/// same just-released port and the later server fails `EADDRINUSE`.
pub fn free_port() -> u16 {
    static ISSUED: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    let issued = ISSUED.get_or_init(|| Mutex::new(HashSet::new()));
    loop {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind a free port");
        let port = listener.local_addr().expect("local addr").port();
        if issued.lock().expect("issued port set").insert(port) {
            return port;
        }
    }
}
