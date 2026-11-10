//! The CDP inspector host behind `--inspect`.
//!
//! deno_core already speaks the Chrome DevTools Protocol through its
//! `JsRuntimeInspector`, and the runtime's event loop pumps it automatically
//! once `deno_core::RuntimeOptions::inspector` is set. This module supplies only
//! the missing transport: a small HTTP surface (`/json`, `/json/version`,
//! `/json/protocol`) that `chrome://inspect` and DevTools discover the target
//! through, plus a WebSocket that bridges one DevTools client to one inspector
//! session.
//!
//! The server runs on its own thread so that `--inspect-brk` — which blocks the
//! runtime thread until a frontend attaches — can still accept the connection.

use std::io;
use std::net::TcpListener as StdListener;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use deno_core::futures::channel::mpsc::UnboundedSender;
use deno_core::InspectorSessionProxy;
use tokio::net::TcpListener;

use super::options::InspectorOptions;

mod http;
mod ws;

/// The single target DevTools attaches to. Shared by the HTTP routes and the
/// websocket URL printed at startup.
struct Target {
    host: String,
    port: u16,
    id: String,
    path: String,
    title: String,
    url: String,
    ws_url: String,
}

impl Target {
    fn new(host: String, port: u16, url: String) -> Self {
        let id = target_id();
        let path = format!("/{id}");
        let ws_url = format!("ws://{host}:{port}{path}");
        let title = title_of(&url);
        Self {
            host,
            port,
            id,
            path,
            title,
            url,
            ws_url,
        }
    }
}

/// Start the inspector for this runtime and, under `--inspect-brk`, block until
/// a frontend attaches. A no-op when `--inspect` was not passed.
pub(crate) fn maybe_start(
    js: &mut deno_core::JsRuntime,
    config: &Option<InspectorOptions>,
    entry_url: &str,
) -> Result<(), crate::Error> {
    let Some(config) = config.clone() else {
        return Ok(());
    };
    let handle = js.inspector();
    start(&config, handle.get_session_sender(), entry_url.to_string()).map_err(crate::Error::Io)?;
    if config.break_on_start {
        handle.wait_for_session_and_break_on_next_statement();
    }
    Ok(())
}

/// Bind the CDP server, print its `ws://` URL the way Node does, and serve it
/// on a dedicated thread. New sessions are handed to the runtime's inspector
/// through `sessions`.
pub fn start(
    config: &InspectorOptions,
    sessions: UnboundedSender<InspectorSessionProxy>,
    entry_url: String,
) -> io::Result<()> {
    let listener = StdListener::bind((config.host.as_str(), config.port))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let target = Arc::new(Target::new(advertised_host(&config.host), port, entry_url));
    eprintln!("Debugger listening on {}", target.ws_url);
    eprintln!("For help, see: https://nodejs.org/en/docs/inspector");
    std::thread::Builder::new()
        .name("jsrex-inspector".to_string())
        .spawn(move || serve(listener, sessions, target))
        .map(|_| ())
}

fn serve(
    listener: StdListener,
    sessions: UnboundedSender<InspectorSessionProxy>,
    target: Arc<Target>,
) {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    runtime.block_on(async move {
        let Ok(listener) = TcpListener::from_std(listener) else {
            return;
        };
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let sessions = sessions.clone();
            let target = Arc::clone(&target);
            tokio::spawn(async move {
                let _ = ws::serve(stream, sessions, target).await;
            });
        }
    });
}

/// A per-process target id. URL-safe, unique enough for one DevTools client,
/// and derived from the clock so two jsrex processes on one host never collide.
fn target_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:08x}{:016x}", std::process::id(), nanos)
}

fn title_of(url: &str) -> String {
    match url.rsplit('/').next() {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => "jsrex".to_string(),
    }
}

/// A host that is safe to place in a `ws://host:port` URL: a wildcard bind is
/// advertised as loopback, and an IPv6 literal is bracketed.
fn advertised_host(host: &str) -> String {
    match host {
        "0.0.0.0" => "127.0.0.1".to_string(),
        "::" => "[::1]".to_string(),
        other if other.contains(':') => format!("[{}]", other.trim_matches(&['[', ']'][..])),
        other => other.to_string(),
    }
}
