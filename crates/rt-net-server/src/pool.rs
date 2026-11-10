//! The `SO_REUSEPORT` thread pool: N runtime threads serving one port.
//!
//! [`serve_threads`] binds a [`ListenerPool`] (every listener bound before it
//! returns — clean startup), then spawns one runtime thread per listener. Each
//! thread runs its own `rt-ring` reactor and its own [`Server`](crate::Server)
//! on its pooled listener, so the kernel load-balances incoming connections
//! across the group. Shutdown joins every thread and closes every listener.
//!
//! This is the mechanism behind `serve({ port, threads: N })`. The
//! single-threaded [`serve`](crate::serve) path is unchanged.

use std::io;
use std::net::SocketAddr;
use std::os::unix::io::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rt_ring::net::ListenerPool;
use rt_ring::Reactor;
use rt_signals::Signals;

use crate::server::{serve_on_fd, Bind, Handler, ServeConfig};

/// A running pool of server threads sharing one `addr:port`.
pub struct ServerPool {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,
}

impl ServerPool {
    /// The address the pool is listening on (resolves an ephemeral port `0`).
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// The number of running server threads.
    pub fn threads(&self) -> usize {
        self.handles.len()
    }

    /// Stop every thread and join it (closing each listener).
    pub fn shutdown(mut self) {
        self.stop_and_join();
    }

    fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for ServerPool {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

/// Bind `threads` `SO_REUSEPORT` listeners on `config`'s TCP address and run one
/// server thread per listener.
///
/// Each thread gets its own handler from `new_handler`, its own reactor, and its
/// own signals registry. Startup is clean: the pool returns only once **every**
/// thread has its server bound and is accepting (or returns the first thread's
/// error, having torn the others down). TCP only — `SO_REUSEPORT` has no Unix
/// analogue.
pub fn serve_threads<H, F>(
    config: ServeConfig,
    threads: usize,
    new_handler: F,
) -> io::Result<ServerPool>
where
    H: Handler + Send + 'static,
    F: Fn(usize) -> H,
{
    assert!(threads > 0, "serve_threads: threads must be > 0");
    let addr = match &config.bind {
        Bind::Tcp(addr) => *addr,
        Bind::Unix(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt-net: serve_threads requires a TCP bind (SO_REUSEPORT has no Unix analogue)",
            ))
        }
    };

    // Bind the whole pool first: all listeners exist before any thread starts.
    let mut pool = ListenerPool::bind(addr, threads, config.backlog)?;
    let bound = pool.local_addr();

    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel::<io::Result<()>>();
    let mut handles = Vec::with_capacity(threads);

    for i in 0..threads {
        let fd: OwnedFd = pool
            .take(0)
            .ok_or_else(|| io::Error::other("rt-net: listener pool exhausted"))?;
        let stop = Arc::clone(&stop);
        let handler = new_handler(i);
        let ready = ready_tx.clone();
        let handle = thread::Builder::new()
            .name(format!("jsrex-serve-{i}"))
            .spawn(move || run_thread(fd, bound, stop, handler, ready))?;
        handles.push(handle);
    }
    drop(ready_tx);

    // Clean startup: wait for every thread to report ready, or fail fast.
    for _ in 0..threads {
        match ready_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                stop.store(true, Ordering::SeqCst);
                for handle in handles {
                    let _ = handle.join();
                }
                return Err(e);
            }
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                for handle in handles {
                    let _ = handle.join();
                }
                return Err(io::Error::other(
                    "rt-net: a serve thread died during startup",
                ));
            }
        }
    }

    Ok(ServerPool {
        addr: bound,
        stop,
        handles,
    })
}

/// One server thread: build a runtime, serve the pooled listener, tick until
/// asked to stop.
fn run_thread<H: Handler + Send + 'static>(
    fd: OwnedFd,
    local: SocketAddr,
    stop: Arc<AtomicBool>,
    handler: H,
    ready: mpsc::Sender<io::Result<()>>,
) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };

    let outcome: io::Result<()> = rt.block_on(async move {
        let reactor = Arc::new(Reactor::new(1024)?);
        let mut signals = Signals::new();
        let mut server =
            match serve_on_fd(Arc::clone(&reactor), fd, Some(local), &mut signals, handler) {
                Ok(server) => server,
                Err(e) => {
                    let _ = ready.send(Err(io::Error::new(e.kind(), e.to_string())));
                    return Err(e);
                }
            };
        // Bound and accepting: startup is done for this thread.
        let _ = ready.send(Ok(()));
        while !stop.load(Ordering::Relaxed) {
            server.tick(&mut signals)?;
            reactor.wait(Duration::from_millis(1)).await?;
        }
        Ok(())
    });

    if let Err(e) = outcome {
        // Startup errors were already reported through `ready`; a loop-time
        // error just ends this thread. Never silent.
        eprintln!("rt-net: serve thread ended: {e}");
    }
}
