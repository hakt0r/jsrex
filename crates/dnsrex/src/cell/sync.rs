use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use rt_cells::{Cell, Next};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::KEY;
use crate::control::{client, frame::Kind, server};
use crate::server::Shared;
use crate::zone::Db;

const RETRY_MIN: Duration = Duration::from_millis(250);
const RETRY_MAX: Duration = Duration::from_secs(5);

pub struct SyncConfig {
    pub peers: Vec<String>,
    pub token: Option<String>,
    pub accept: Option<SocketAddr>,
}

struct Peer {
    url: String,
    cursor: u64,
    retry_at: Instant,
    backoff: Duration,
    force_snapshot: bool,
}

pub fn spawn(cell: Cell, shared: Arc<Shared>, config: SyncConfig) -> io::Result<()> {
    std::thread::Builder::new()
        .name("dnsrex-cell".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("dnsrex: cell runtime: {error}");
                    return;
                }
            };
            runtime.block_on(async move {
                if let Err(error) = run(cell, Arc::clone(&shared), config).await {
                    eprintln!("dnsrex: cell sync stopped: {error}");
                    shared.stop();
                }
            });
        })?;
    Ok(())
}

async fn run(cell: Cell, shared: Arc<Shared>, config: SyncConfig) -> io::Result<()> {
    if let Some(addr) = config.accept {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        let server_cell = cell.clone();
        let server_shared = Arc::clone(&shared);
        let stop = Arc::clone(&shared);
        let token = config.token.clone();
        tokio::spawn(async move {
            if let Err(error) = server::serve(listener, server_cell, token, server_shared).await {
                eprintln!("dnsrex: replication listener: {error}");
                stop.stop();
            }
        });
    }
    let notify = Arc::new(Notify::new());
    let watch = watch_loop(cell.clone(), Arc::clone(&shared), Arc::clone(&notify));
    let push = push_loop(cell, shared, config, notify);
    tokio::try_join!(watch, push)?;
    Ok(())
}

async fn watch_loop(cell: Cell, shared: Arc<Shared>, notify: Arc<Notify>) -> io::Result<()> {
    let watch = cell.watch(KEY)?;
    let mut cursor = cell.seq();
    rebuild(&cell, &shared, cursor);
    loop {
        if shared.stopped() {
            return Ok(());
        }
        let seq = match watch.next(cursor).await? {
            Next::Commit(commit) => commit.seq,
            Next::Gap { to, .. } => to,
        };
        cursor = seq;
        rebuild(&cell, &shared, seq);
        notify.notify_one();
    }
}

fn rebuild(cell: &Cell, shared: &Shared, seq: u64) {
    match cell.get(KEY) {
        Ok(Some(bytes)) => match super::load(&bytes) {
            Ok(db) => shared.install(db, seq),
            Err(error) => {
                shared.stats.cell_failures.fetch_add(1, Ordering::Relaxed);
                eprintln!("dnsrex: zone blob rejected: {error}");
            }
        },
        Ok(None) => shared.install(Db::empty(), seq),
        Err(error) => {
            shared.stats.cell_failures.fetch_add(1, Ordering::Relaxed);
            eprintln!("dnsrex: cell read failed: {error}");
        }
    }
}

async fn push_loop(
    cell: Cell,
    shared: Arc<Shared>,
    config: SyncConfig,
    notify: Arc<Notify>,
) -> io::Result<()> {
    if config.peers.is_empty() {
        loop {
            if shared.stopped() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    let mut peers = HashMap::new();
    for url in &config.peers {
        peers.insert(
            url.clone(),
            Peer {
                url: url.clone(),
                cursor: 0,
                retry_at: Instant::now(),
                backoff: RETRY_MIN,
                force_snapshot: false,
            },
        );
    }
    let mut tick = tokio::time::interval(RETRY_MIN);
    loop {
        if shared.stopped() {
            return Ok(());
        }
        tokio::select! {
            _ = notify.notified() => {}
            _ = tick.tick() => {}
        }
        for peer in peers.values_mut() {
            if Instant::now() < peer.retry_at {
                continue;
            }
            if let Err(error) = push_peer(&cell, peer, config.token.as_deref()).await {
                eprintln!("dnsrex: push {} failed: {error}", peer.url);
                peer.force_snapshot = peer.force_snapshot || error.kind() == io::ErrorKind::InvalidData;
                peer.retry_at = Instant::now() + peer.backoff;
                peer.backoff = (peer.backoff * 2).min(RETRY_MAX);
            } else {
                peer.retry_at = Instant::now();
                peer.backoff = RETRY_MIN;
            }
        }
    }
}

async fn push_peer(cell: &Cell, peer: &mut Peer, token: Option<&str>) -> io::Result<()> {
    let remote = match client::status(&peer.url, token).await {
        Ok(status) => status.seq,
        Err(_) => peer.cursor,
    };
    let segment = cell.export(remote)?;
    if !peer.force_snapshot && segment.seq() <= remote {
        return Ok(());
    }
    let (kind, payload) = if peer.force_snapshot || segment.snapshot_required() {
        (Kind::Snapshot, cell.export_snapshot()?.bytes)
    } else {
        (Kind::Segment, segment.encode()?)
    };
    let ack = client::send(&peer.url, token, kind, &payload).await?;
    peer.cursor = ack.seq;
    peer.force_snapshot = false;
    Ok(())
}
