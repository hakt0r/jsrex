use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use rt_ring::{Completion, Reactor};
use rt_signals::Signals;

use super::{NetBind, NetServer};
use crate::engine::RING_ENTRIES;

/// The acceptor side of `serve({ threads: N })`: N native threads, each binding
/// the same `SO_REUSEPORT` port and handing every accepted socket to a serving
/// runtime over a [`rt_ring::net::handoff`] channel. The threads only accept —
/// they never build a runtime or run the JS handler — so accepts fan out across
/// cores while the handler stays wherever the developer put it (the default
/// shared-state runtime, or `N` explicit workers). Stopping and joining happens
/// on drop.
pub(crate) struct AcceptPool {
    stop: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,
}

impl AcceptPool {
    /// Spawn `threads` acceptor threads feeding `channel`.
    pub(crate) fn spawn(bind: NetBind, threads: usize, channel: String) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::with_capacity(threads);
        for index in 0..threads {
            let handle = spawn_one(bind.clone(), channel.clone(), Arc::clone(&stop), index)?;
            handles.push(handle);
        }
        Ok(Self { stop, handles })
    }

    fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for AcceptPool {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

fn spawn_one(
    bind: NetBind,
    channel: String,
    stop: Arc<AtomicBool>,
    index: usize,
) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(format!("jsrex-accept-{index}"))
        .spawn(move || run(bind, channel, stop))
}

fn run(bind: NetBind, channel: String, stop: Arc<AtomicBool>) {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
    else {
        return;
    };
    if let Err(error) = runtime.block_on(tick_loop(bind, channel, stop)) {
        eprintln!("rt:net: acceptor thread ended: {error}");
    }
}

async fn tick_loop(bind: NetBind, channel: String, stop: Arc<AtomicBool>) -> io::Result<()> {
    let reactor = Arc::new(Reactor::new(RING_ENTRIES)?);
    let mut signals = Signals::new();
    let mut server =
        NetServer::dispatch_server(Arc::clone(&reactor), bind, true, channel, &mut signals)?;
    let mut completions: Vec<Completion> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        reactor.drain(&mut completions);
        server.tick(&mut signals, &completions);
        completions.clear();
        reactor.wait(Duration::from_millis(2)).await?;
    }
    Ok(())
}
